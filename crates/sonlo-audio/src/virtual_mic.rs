//! macOS `CoreAudio` HAL verification for `P0-4` / `TR24` (visible read-only virtual mic +
//! hidden write-only endpoint), real loopback self-test, and test-mode speaker monitoring.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use serde::{Deserialize, Serialize};

use sonlo_core::types::{DeviceManifest, SonloError};

use crate::resampler::StreamingMonoResampler;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VirtualMicDriverInspection {
    pub visible_mic_uid: String,
    pub hidden_writer_uid: String,
    pub visible_mic_in_public_list: bool,
    pub hidden_writer_excluded_from_public_list: bool,
    pub visible_mic_device_id: Option<u32>,
    pub visible_mic_input_channels: u32,
    pub visible_mic_output_channels: u32,
    pub hidden_writer_device_id: Option<u32>,
    pub hidden_writer_input_channels: u32,
    pub hidden_writer_output_channels: u32,
    pub hidden_writer_sample_rate: Option<u32>,
    pub default_input_uid: Option<String>,
    pub default_output_uid: Option<String>,
    pub default_hijacked: bool,
    pub tr24_isolation_passed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoopbackVerificationReport {
    pub inspection: VirtualMicDriverInspection,
    pub driver_sample_rate: u32,
    pub written_mono_samples: usize,
    pub captured_mono_samples: usize,
    pub captured_rms: f32,
    pub captured_peak: f32,
    pub non_zero_loopback: bool,
    pub monitored_to_speakers: bool,
}

/// Lock-free jitter pre-buffer state machine for real-time audio output callbacks.
///
/// Prevents WebSocket burst jitter (e.g. 40-100 ms inter-packet gaps from Live AI models) from
/// immediately starving `CoreAudio` output callbacks and causing audible syllable/word dropouts:
/// - On utterance onset, holds silence until `initial_prime_samples` (e.g. 120 ms) accumulate,
///   or immediately starts if `draining` is set (short utterances / turn end).
/// - Once primed, plays continuously; if a severe network stall empties the ring mid-utterance,
///   re-arms a shorter `rebuffer_samples` (e.g. 80 ms) cushion before resuming.
#[derive(Debug, Clone)]
pub struct JitterPlaybackGate {
    initial_prime_samples: usize,
    rebuffer_samples: usize,
    primed: bool,
    has_played_once: bool,
}

impl JitterPlaybackGate {
    pub fn for_sample_rate(sample_rate: u32) -> Self {
        let initial_prime_samples = ((sample_rate as usize) * 120) / 1000; // 120 ms onset cushion
        let rebuffer_samples = ((sample_rate as usize) * 80) / 1000; // 80 ms underrun re-buffer
        Self {
            initial_prime_samples: initial_prime_samples.max(256),
            rebuffer_samples: rebuffer_samples.max(128),
            primed: false,
            has_played_once: false,
        }
    }

    pub fn with_thresholds(initial_prime_samples: usize, rebuffer_samples: usize) -> Self {
        Self {
            initial_prime_samples: initial_prime_samples.max(1),
            rebuffer_samples: rebuffer_samples.max(1),
            primed: false,
            has_played_once: false,
        }
    }

    /// Returns `true` if the output callback should pop samples from the ring buffer now, or
    /// `false` if it should emit silence while pre-buffering. Also reports whether an unexpected
    /// mid-stream underrun just occurred (ring emptied while `!draining`).
    pub fn should_play(&mut self, available_samples: usize, draining: bool) -> (bool, bool) {
        if self.primed {
            if available_samples > 0 {
                (true, false)
            } else {
                self.primed = false;
                if draining {
                    self.has_played_once = false;
                    (false, false)
                } else {
                    (false, true)
                }
            }
        } else {
            if available_samples == 0 {
                if draining {
                    self.has_played_once = false;
                }
                return (false, false);
            }
            let threshold = if self.has_played_once {
                self.rebuffer_samples
            } else {
                self.initial_prime_samples
            };
            if draining || available_samples >= threshold {
                self.primed = true;
                self.has_played_once = true;
                (true, false)
            } else {
                (false, false)
            }
        }
    }

    /// Records a mid-callback underrun (ring emptied mid-frame while `!draining`),
    /// unpriming the gate so playback re-buffers to `rebuffer_samples` before resuming.
    pub fn on_underrun(&mut self) {
        self.primed = false;
        self.has_played_once = true;
    }

    /// Records normal end-of-utterance drain completion (ring emptied while `draining`).
    pub fn on_drain_complete(&mut self) {
        self.primed = false;
        self.has_played_once = false;
    }

    pub fn reset(&mut self) {
        self.primed = false;
        self.has_played_once = false;
    }

    pub fn is_primed(&self) -> bool {
        self.primed
    }
}

fn validate_sample_rate(rate: u32, label: &str) -> Result<u32, SonloError> {
    if (8_000..=384_000).contains(&rate) {
        Ok(rate)
    } else {
        Err(SonloError::Audio(format!(
            "invalid {label} sample rate: {rate} Hz (expected 8000..=384000)"
        )))
    }
}

fn fade_samples_for_rate(sample_rate: u32) -> usize {
    (((u64::from(sample_rate) * 3) / 1000) as usize).clamp(16, 256)
}

/// Real-time lock-free sample puller for a single output callback invocation.
/// Detects both callback-boundary and mid-callback underruns, unprimes `JitterPlaybackGate`,
/// and smoothly fades remaining samples down to `0.0` before silence.
struct CallbackUnderrunPuller {
    playing: bool,
    draining: bool,
    fade_samples: usize,
    fade_rem: usize,
    fade_total: usize,
    fade_start: f32,
}

impl CallbackUnderrunPuller {
    fn begin(
        available_samples: usize,
        draining: bool,
        total_frames: usize,
        fade_samples: usize,
        last_sample: f32,
        jitter_gate: &mut JitterPlaybackGate,
        underruns: &AtomicUsize,
    ) -> Self {
        let (playing, boundary_underrun) = jitter_gate.should_play(available_samples, draining);
        let mut fade_rem = 0usize;
        let mut fade_total = 0usize;
        let mut fade_start = 0.0_f32;
        if boundary_underrun {
            underruns.fetch_add(1, Ordering::Relaxed);
            if last_sample.abs() > 1e-6 && total_frames > 0 {
                fade_total = total_frames.min(fade_samples);
                fade_rem = fade_total;
                fade_start = last_sample;
            }
        }
        Self {
            playing,
            draining,
            fade_samples,
            fade_rem,
            fade_total,
            fade_start,
        }
    }

    #[inline]
    fn next_sample(
        &mut self,
        remaining_frames: usize,
        cons: &mut ringbuf::HeapCons<f32>,
        last_sample: &mut f32,
        jitter_gate: &mut JitterPlaybackGate,
        underruns: &AtomicUsize,
    ) -> f32 {
        if self.playing {
            if let Some(v) = cons.try_pop() {
                *last_sample = v;
                return v;
            }
            self.playing = false;
            if self.draining {
                jitter_gate.on_drain_complete();
            } else {
                underruns.fetch_add(1, Ordering::Relaxed);
                jitter_gate.on_underrun();
            }
            if last_sample.abs() > 1e-6 && remaining_frames > 0 {
                self.fade_total = remaining_frames.min(self.fade_samples);
                self.fade_rem = self.fade_total;
                self.fade_start = *last_sample;
            } else {
                *last_sample = 0.0;
                return 0.0;
            }
        }

        if self.fade_rem > 0 {
            self.fade_rem -= 1;
            let gain = self.fade_rem as f32 / self.fade_total as f32;
            let v = self.fade_start * gain;
            *last_sample = v;
            v
        } else {
            *last_sample = 0.0;
            0.0
        }
    }
}

/// Linear mono resampler (e.g., Sonlo AI Live 24 kHz -> `CoreAudio` 48 kHz).
pub fn resample_linear_mono(samples: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if samples.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as u64 * u64::from(dst_rate)) / u64::from(src_rate)) as usize;
    let ratio = f64::from(src_rate) / f64::from(dst_rate);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let s0 = samples[idx.min(samples.len() - 1)];
        let s1 = samples[(idx + 1).min(samples.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

/// Converts PCM16 mono samples to normalized `f32` (`-1.0..=1.0`).
pub fn pcm16_to_f32(samples: &[i16]) -> Vec<f32> {
    samples.iter().map(|&s| f32::from(s) / 32768.0).collect()
}

/// Test-mode direct audible playback of mono `f32` audio on the system default speakers.
pub fn play_mono_to_default_speakers(
    samples: &[f32],
    sample_rate: u32,
) -> Result<(String, u32, usize), SonloError> {
    if samples.is_empty() {
        return Ok(("none".into(), sample_rate, 0));
    }
    let host = cpal::default_host();
    let dev = host
        .default_output_device()
        .ok_or_else(|| SonloError::Audio("no default output speaker device available".into()))?;
    let dev_name = dev.name().unwrap_or_else(|_| "unknown".into());
    let cfg = dev
        .default_output_config()
        .map_err(|e| SonloError::Audio(format!("default_output_config failed: {e}")))?;
    let out_rate = validate_sample_rate(cfg.sample_rate().0, "default speaker output")?;
    let out_channels = (cfg.channels() as usize).max(1);

    let resampled = resample_linear_mono(samples, sample_rate, out_rate);
    let total_frames = resampled.len();
    let data = Arc::new(resampled);
    let cursor = Arc::new(AtomicUsize::new(0));
    let done = Arc::new(AtomicBool::new(false));

    let data_cb = Arc::clone(&data);
    let cursor_cb = Arc::clone(&cursor);
    let done_cb = Arc::clone(&done);

    let stream = dev
        .build_output_stream(
            &cfg.into(),
            move |buf: &mut [f32], _| {
                let mut idx = cursor_cb.load(Ordering::Relaxed);
                for frame in buf.chunks_mut(out_channels) {
                    let s = if idx < data_cb.len() {
                        let v = data_cb[idx];
                        idx += 1;
                        v
                    } else {
                        done_cb.store(true, Ordering::Release);
                        0.0
                    };
                    for ch in frame.iter_mut() {
                        *ch = s;
                    }
                }
                cursor_cb.store(idx, Ordering::Relaxed);
            },
            |err| tracing::warn!(error = %err, "speaker monitor playback error"),
            None,
        )
        .map_err(|e| SonloError::Audio(format!("build_output_stream failed: {e}")))?;

    stream
        .play()
        .map_err(|e| SonloError::Audio(format!("speaker stream play failed: {e}")))?;

    let duration_ms = ((total_frames as u64 * 1000) / u64::from(out_rate.max(1))) + 250;
    let start = std::time::Instant::now();
    while !done.load(Ordering::Acquire)
        && start.elapsed() < Duration::from_millis(duration_ms + 1500)
    {
        std::thread::sleep(Duration::from_millis(25));
    }
    std::thread::sleep(Duration::from_millis(120));
    drop(stream);

    Ok((dev_name, out_rate, total_frames))
}

#[cfg(target_os = "macos")]
mod macos_hal {
    use super::{
        fade_samples_for_rate, resample_linear_mono, validate_sample_rate, Arc, AtomicBool,
        AtomicU64, AtomicUsize, CallbackUnderrunPuller, Consumer, DeviceManifest, DeviceTrait,
        Duration, HeapRb, HostTrait, JitterPlaybackGate, LoopbackVerificationReport, Observer,
        Ordering, Producer, SonloError, Split, StreamTrait, StreamingMonoResampler,
        VirtualMicDriverInspection,
    };
    use core_foundation_sys::base::{kCFAllocatorDefault, CFRelease, OSStatus};
    use core_foundation_sys::string::{
        kCFStringEncodingUTF8, CFStringCreateWithBytes, CFStringGetCString, CFStringGetLength,
        CFStringGetMaximumSizeForEncoding, CFStringRef,
    };
    use coreaudio_sys::{
        kAudioDevicePropertyDeviceUID, kAudioDevicePropertyNominalSampleRate,
        kAudioDevicePropertyStreamConfiguration, kAudioDevicePropertyStreamFormat,
        kAudioFormatFlagIsFloat, kAudioFormatLinearPCM, kAudioHardwarePropertyDefaultInputDevice,
        kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices,
        kAudioHardwarePropertyTranslateUIDToDevice, kAudioObjectPropertyElementMain,
        kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeInput,
        kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, kAudioObjectUnknown,
        AudioBuffer, AudioBufferList, AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID,
        AudioDeviceID, AudioDeviceIOProcID, AudioDeviceStart, AudioDeviceStop,
        AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectPropertyAddress,
        AudioStreamBasicDescription, AudioTimeStamp,
    };
    use std::ffi::c_void;
    use std::ptr;

    fn cfstring_from_str(s: &str) -> CFStringRef {
        // SAFETY: `s.as_ptr()` is valid UTF-8 for `s.len()` bytes for the duration of the call;
        // CoreFoundation copies the bytes into a newly allocated `CFString` (caller releases).
        unsafe {
            CFStringCreateWithBytes(
                kCFAllocatorDefault,
                s.as_ptr(),
                s.len() as isize,
                kCFStringEncodingUTF8,
                0,
            )
        }
    }

    fn cfstring_to_string(cf: CFStringRef) -> Option<String> {
        if cf.is_null() {
            return None;
        }
        // SAFETY: `cf` is verified non-null above and points to a valid `CFStringRef` owned by the caller.
        unsafe {
            let len = CFStringGetLength(cf);
            let max_size = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
            let mut buf = vec![0u8; max_size as usize];
            if CFStringGetCString(
                cf,
                buf.as_mut_ptr().cast::<i8>(),
                max_size,
                kCFStringEncodingUTF8,
            ) != 0
            {
                let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                String::from_utf8(buf[..nul].to_vec()).ok()
            } else {
                None
            }
        }
    }

    fn get_device_uid(device_id: AudioDeviceID) -> Option<String> {
        if device_id == kAudioObjectUnknown {
            return None;
        }
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyDeviceUID,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut cf_uid: CFStringRef = ptr::null();
        let mut size = std::mem::size_of::<CFStringRef>() as u32;
        // SAFETY: `addr`, `size`, and `cf_uid` are valid stack pointers matching the `CFStringRef`
        // output property layout expected by `kAudioDevicePropertyDeviceUID`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut cf_uid).cast::<c_void>(),
            )
        };
        if status != 0 || cf_uid.is_null() {
            return None;
        }
        let s = cfstring_to_string(cf_uid);
        // SAFETY: `cf_uid` is a non-null CoreFoundation object retained for us by CoreAudio.
        unsafe { CFRelease(cf_uid.cast::<c_void>()) };
        s
    }

    fn list_public_device_ids() -> Vec<AudioDeviceID> {
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut size: u32 = 0;
        // SAFETY: `addr` and `size` are valid stack pointers for querying the system device list size.
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                kAudioObjectSystemObject,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
            )
        };
        if status != 0 || size == 0 {
            return Vec::new();
        }
        let count = size as usize / std::mem::size_of::<AudioDeviceID>();
        let mut ids = vec![0u32; count];
        // SAFETY: `ids` has capacity for `count` `AudioDeviceID`s matching `size` bytes.
        let status = unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ids.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status != 0 {
            return Vec::new();
        }
        let returned_count = ((size as usize) / std::mem::size_of::<AudioDeviceID>()).min(count);
        ids.truncate(returned_count);
        ids
    }

    fn translate_uid_to_device(uid: &str) -> Option<AudioDeviceID> {
        let cf_uid = cfstring_from_str(uid);
        if cf_uid.is_null() {
            return None;
        }
        let mut dev_id: AudioDeviceID = kAudioObjectUnknown;
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyTranslateUIDToDevice,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut size = std::mem::size_of::<AudioDeviceID>() as u32;
        // SAFETY: `cf_uid` is a valid non-null `CFStringRef` passed as qualifier data, and
        // `dev_id` is a valid mutable `AudioDeviceID` matching `size`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject,
                ptr::from_ref(&addr),
                std::mem::size_of::<CFStringRef>() as u32,
                ptr::from_ref(&cf_uid).cast::<c_void>(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut dev_id).cast::<c_void>(),
            )
        };
        // SAFETY: `cf_uid` was created by `cfstring_from_str` and is non-null.
        unsafe { CFRelease(cf_uid.cast::<c_void>()) };
        if status == 0 && dev_id != kAudioObjectUnknown {
            Some(dev_id)
        } else {
            None
        }
    }

    fn get_default_device_uid(selector: u32) -> Option<String> {
        let addr = AudioObjectPropertyAddress {
            mSelector: selector,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut dev_id: AudioDeviceID = kAudioObjectUnknown;
        let mut size = std::mem::size_of::<AudioDeviceID>() as u32;
        // SAFETY: `addr`, `size`, and `dev_id` are valid pointers matching `AudioDeviceID`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                kAudioObjectSystemObject,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut dev_id).cast::<c_void>(),
            )
        };
        if status == 0 {
            get_device_uid(dev_id)
        } else {
            None
        }
    }

    fn get_channel_count(device_id: AudioDeviceID, scope: u32) -> u32 {
        const {
            assert!(std::mem::align_of::<AudioBufferList>() <= std::mem::align_of::<u64>());
        }
        let header_size = std::mem::offset_of!(AudioBufferList, mBuffers);
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyStreamConfiguration,
            mScope: scope,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut size: u32 = 0;
        // SAFETY: `addr` and `size` are valid stack pointers for querying stream configuration size.
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
            )
        };
        if status != 0 || (size as usize) < header_size {
            return 0;
        }
        // Use 8-byte aligned backing storage so casting to `*const AudioBufferList` satisfies alignment.
        let alloc_bytes = (size as usize).max(std::mem::size_of::<AudioBufferList>());
        let words = alloc_bytes.div_ceil(std::mem::size_of::<u64>());
        let mut raw = vec![0u64; words];
        let raw_bytes = raw.len() * std::mem::size_of::<u64>();
        // SAFETY: `raw` is 8-byte aligned and holds at least `size` bytes for CoreAudio to fill.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                raw.as_mut_ptr().cast::<c_void>(),
            )
        };
        let returned = size as usize;
        if status != 0 || returned < header_size || returned > raw_bytes {
            return 0;
        }
        let max_bufs = (returned - header_size) / std::mem::size_of::<AudioBuffer>();
        let abl_ptr = raw.as_ptr().cast::<AudioBufferList>();
        // SAFETY: `abl_ptr` is 8-byte aligned and points to `returned >= header_size` initialized
        // bytes; raw pointer projection avoids constructing `&AudioBufferList` over the flexible array.
        let num_bufs = unsafe { ptr::addr_of!((*abl_ptr).mNumberBuffers).read() } as usize;
        if num_bufs == 0 || num_bufs > max_bufs {
            return 0;
        }
        // SAFETY: `num_bufs <= max_bufs` guarantees `num_bufs` `AudioBuffer` entries fit strictly
        // within the `returned` bytes populated by CoreAudio at `mBuffers`.
        let buffers = unsafe {
            let bufs_ptr = ptr::addr_of!((*abl_ptr).mBuffers).cast::<AudioBuffer>();
            std::slice::from_raw_parts(bufs_ptr, num_bufs)
        };
        buffers.iter().map(|b| b.mNumberChannels).sum()
    }

    fn verify_output_float32_format(device_id: AudioDeviceID) -> Result<(), SonloError> {
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyStreamFormat,
            mScope: kAudioObjectPropertyScopeOutput,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut asbd = AudioStreamBasicDescription::default();
        let mut size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
        // SAFETY: `addr`, `size`, and `asbd` are valid stack pointers matching `AudioStreamBasicDescription`.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut asbd).cast::<c_void>(),
            )
        };
        if status != 0 || (size as usize) < std::mem::size_of::<AudioStreamBasicDescription>() {
            return Err(SonloError::Audio(format!(
                "failed to query CoreAudio output stream format on device {device_id}: OSStatus {status}"
            )));
        }
        if asbd.mFormatID != kAudioFormatLinearPCM
            || (asbd.mFormatFlags & kAudioFormatFlagIsFloat) == 0
            || asbd.mBitsPerChannel != 32
        {
            return Err(SonloError::Audio(format!(
                "unsupported CoreAudio output stream format on device {device_id}: format_id={}, flags={:#x}, bits={}",
                asbd.mFormatID, asbd.mFormatFlags, asbd.mBitsPerChannel
            )));
        }
        Ok(())
    }

    fn get_nominal_sample_rate(device_id: AudioDeviceID) -> Option<u32> {
        let addr = AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyNominalSampleRate,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut rate: f64 = 0.0;
        let mut size = std::mem::size_of::<f64>() as u32;
        // SAFETY: `addr`, `size`, and `rate` are valid stack pointers matching `f64` sample rate.
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
                ptr::from_ref(&addr),
                0,
                ptr::null(),
                ptr::from_mut(&mut size),
                ptr::from_mut(&mut rate).cast::<c_void>(),
            )
        };
        if status == 0 && rate.is_finite() && (8_000.0..=384_000.0).contains(&rate) {
            Some(rate.round() as u32)
        } else {
            None
        }
    }

    pub fn inspect(manifest: &DeviceManifest) -> VirtualMicDriverInspection {
        let public_uids: Vec<String> = list_public_device_ids()
            .into_iter()
            .filter_map(get_device_uid)
            .collect();

        let visible_mic_in_public_list = public_uids.iter().any(|u| u == &manifest.main_device_uid);
        let hidden_writer_excluded_from_public_list =
            !public_uids.iter().any(|u| u == &manifest.mirror_device_uid);

        let visible_mic_device_id = translate_uid_to_device(&manifest.main_device_uid);
        let hidden_writer_device_id = translate_uid_to_device(&manifest.mirror_device_uid);

        let (visible_mic_input_channels, visible_mic_output_channels) = visible_mic_device_id
            .map_or((0, 0), |id| {
                (
                    get_channel_count(id, kAudioObjectPropertyScopeInput),
                    get_channel_count(id, kAudioObjectPropertyScopeOutput),
                )
            });

        let (
            hidden_writer_input_channels,
            hidden_writer_output_channels,
            hidden_writer_sample_rate,
        ) = hidden_writer_device_id.map_or((0, 0, None), |id| {
            (
                get_channel_count(id, kAudioObjectPropertyScopeInput),
                get_channel_count(id, kAudioObjectPropertyScopeOutput),
                get_nominal_sample_rate(id),
            )
        });

        let default_input_uid = get_default_device_uid(kAudioHardwarePropertyDefaultInputDevice);
        let default_output_uid = get_default_device_uid(kAudioHardwarePropertyDefaultOutputDevice);
        let default_hijacked = default_input_uid.as_deref() == Some(&manifest.main_device_uid)
            || default_output_uid.as_deref() == Some(&manifest.main_device_uid)
            || default_input_uid.as_deref() == Some(&manifest.mirror_device_uid)
            || default_output_uid.as_deref() == Some(&manifest.mirror_device_uid);

        let tr24_isolation_passed = visible_mic_in_public_list
            && hidden_writer_excluded_from_public_list
            && visible_mic_device_id.is_some()
            && hidden_writer_device_id.is_some()
            && visible_mic_input_channels > 0
            && visible_mic_output_channels == 0
            && hidden_writer_input_channels == 0
            && hidden_writer_output_channels > 0
            && !default_hijacked;

        VirtualMicDriverInspection {
            visible_mic_uid: manifest.main_device_uid.clone(),
            hidden_writer_uid: manifest.mirror_device_uid.clone(),
            visible_mic_in_public_list,
            hidden_writer_excluded_from_public_list,
            visible_mic_device_id,
            visible_mic_input_channels,
            visible_mic_output_channels,
            hidden_writer_device_id,
            hidden_writer_input_channels,
            hidden_writer_output_channels,
            hidden_writer_sample_rate,
            default_input_uid,
            default_output_uid,
            default_hijacked,
            tr24_isolation_passed,
        }
    }

    struct WriterCtx {
        samples: Vec<f32>,
        cursor: AtomicUsize,
        done: AtomicBool,
    }

    unsafe extern "C" fn hidden_writer_io_proc(
        _in_device: AudioDeviceID,
        _in_now: *const AudioTimeStamp,
        _in_input_data: *const AudioBufferList,
        _in_input_time: *const AudioTimeStamp,
        out_output_data: *mut AudioBufferList,
        _in_output_time: *const AudioTimeStamp,
        in_client_data: *mut c_void,
    ) -> OSStatus {
        if out_output_data.is_null()
            || in_client_data.is_null()
            || (out_output_data as usize) % std::mem::align_of::<AudioBufferList>() != 0
        {
            return 0;
        }
        // SAFETY: `in_client_data` points to the live `WriterCtx` registered with `AudioDeviceCreateIOProcID`
        // (freed only after `AudioDeviceStop` + `AudioDeviceDestroyIOProcID`), and `out_output_data` is a
        // valid aligned CoreAudio-owned `AudioBufferList`. Raw pointer projection avoids forming
        // `&mut AudioBufferList` over the flexible array member.
        let (ctx, buffers) = unsafe {
            let ctx = &*in_client_data.cast::<WriterCtx>();
            let num_bufs = ptr::addr_of!((*out_output_data).mNumberBuffers).read() as usize;
            let bufs_ptr = ptr::addr_of_mut!((*out_output_data).mBuffers).cast::<AudioBuffer>();
            let buffers = if num_bufs == 0 {
                &mut []
            } else {
                std::slice::from_raw_parts_mut(bufs_ptr, num_bufs)
            };
            (ctx, buffers)
        };
        if buffers.is_empty() {
            return 0;
        }

        let start_idx = ctx.cursor.load(Ordering::Relaxed);
        let frames_written: usize;

        if buffers.len() == 1 {
            let b = &mut buffers[0];
            let b_floats = (b.mDataByteSize as usize) / std::mem::size_of::<f32>();
            if b.mData.is_null()
                || (b.mData as usize) % std::mem::align_of::<f32>() != 0
                || b_floats == 0
            {
                return 0;
            }
            let ch = (b.mNumberChannels as usize).max(1);
            // SAFETY: `b.mData` is non-null and `f32`-aligned, and CoreAudio grants exclusive
            // writable access to `b.mDataByteSize` bytes (`>= b_floats * size_of::<f32>()`) for
            // this IOProc callback.
            let slice = unsafe { std::slice::from_raw_parts_mut(b.mData.cast::<f32>(), b_floats) };
            let mut idx = start_idx;
            for frame in slice.chunks_mut(ch) {
                let s = if idx < ctx.samples.len() {
                    let v = ctx.samples[idx];
                    idx += 1;
                    v
                } else {
                    ctx.done.store(true, Ordering::Release);
                    0.0
                };
                for slot in frame.iter_mut() {
                    *slot = s;
                }
            }
            frames_written = idx - start_idx;
        } else {
            // Non-interleaved buffers: validate and bound every buffer independently by its own size.
            let mut max_frames = 0usize;
            for b in buffers.iter_mut() {
                let b_floats = (b.mDataByteSize as usize) / std::mem::size_of::<f32>();
                if b.mData.is_null()
                    || (b.mData as usize) % std::mem::align_of::<f32>() != 0
                    || b_floats == 0
                {
                    continue;
                }
                let ch = (b.mNumberChannels as usize).max(1);
                // SAFETY: `b.mData` is verified non-null and `f32`-aligned with `b_floats` writable
                // `f32` elements owned by CoreAudio for this callback.
                let slice =
                    unsafe { std::slice::from_raw_parts_mut(b.mData.cast::<f32>(), b_floats) };
                let mut local_frames = 0usize;
                for frame in slice.chunks_mut(ch) {
                    let idx = start_idx + local_frames;
                    let s = if idx < ctx.samples.len() {
                        ctx.samples[idx]
                    } else {
                        0.0
                    };
                    for slot in frame.iter_mut() {
                        *slot = s;
                    }
                    local_frames += 1;
                }
                max_frames = max_frames.max(local_frames);
            }
            if max_frames == 0 {
                return 0;
            }
            if start_idx + max_frames >= ctx.samples.len() {
                ctx.done.store(true, Ordering::Release);
                frames_written = ctx.samples.len().saturating_sub(start_idx);
            } else {
                frames_written = max_frames;
            }
        }

        ctx.cursor
            .store(start_idx + frames_written, Ordering::Relaxed);
        0
    }

    pub fn run_loopback(
        manifest: &DeviceManifest,
        input_mono: &[f32],
        input_sample_rate: u32,
        monitor_speakers: bool,
    ) -> Result<LoopbackVerificationReport, SonloError> {
        let inspection = inspect(manifest);
        let writer_id = inspection.hidden_writer_device_id.ok_or_else(|| {
            SonloError::Audio(format!(
                "hidden writer device '{}' not loaded in CoreAudio (driver not loaded or blocked by macOS Gatekeeper/AMFI)",
                manifest.mirror_device_uid
            ))
        })?;
        verify_output_float32_format(writer_id)?;
        let driver_rate = inspection.hidden_writer_sample_rate.unwrap_or(48_000);
        let write_samples = resample_linear_mono(input_mono, input_sample_rate, driver_rate);
        let written_mono_samples = write_samples.len();

        // Open visible Sonlo Virtual Mic input via cpal to read back what the driver loops through.
        let host = cpal::default_host();
        let mic_dev = host
            .input_devices()
            .map_err(|e| SonloError::Audio(format!("input_devices failed: {e}")))?
            .find(|d| d.name().ok().as_deref() == Some(manifest.visible_device_name.as_str()))
            .ok_or_else(|| {
                SonloError::Audio(format!(
                    "visible virtual mic '{}' not found in cpal input devices",
                    manifest.visible_device_name
                ))
            })?;
        let mic_cfg = mic_dev.default_input_config().map_err(|e| {
            SonloError::Audio(format!("virtual mic default_input_config failed: {e}"))
        })?;
        let mic_channels = (mic_cfg.channels() as usize).max(1);
        let mic_rate = validate_sample_rate(mic_cfg.sample_rate().0, "virtual mic input")?;

        // Lock-free SPSC ring: RT mic input callback pushes raw mono samples with zero locks/allocs;
        // non-RT polling thread drains, records `captured`, and resamples to speaker monitor.
        let cap_rb = HeapRb::<f32>::new((mic_rate as usize) * 8);
        let (mut cap_prod, mut cap_cons) = cap_rb.split();

        // Optional real-time test-mode speaker monitor: routes captured virtual mic input to default speakers.
        let (mut monitor_prod, mut monitor_resampler, monitor_stream) = if monitor_speakers {
            let spk = host.default_output_device().ok_or_else(|| {
                SonloError::Audio("no default output speakers for monitor".into())
            })?;
            let spk_cfg = spk
                .default_output_config()
                .map_err(|e| SonloError::Audio(format!("default_output_config failed: {e}")))?;
            let spk_channels = (spk_cfg.channels() as usize).max(1);
            let spk_rate = validate_sample_rate(spk_cfg.sample_rate().0, "speaker monitor output")?;
            let rb = HeapRb::<f32>::new((spk_rate as usize) * 4);
            let (prod, mut cons) = rb.split();
            let stream = spk
                .build_output_stream(
                    &spk_cfg.into(),
                    move |buf: &mut [f32], _| {
                        for frame in buf.chunks_mut(spk_channels) {
                            let s = cons.try_pop().unwrap_or(0.0);
                            for ch in frame.iter_mut() {
                                *ch = s;
                            }
                        }
                    },
                    |err| tracing::warn!(error = %err, "speaker monitor stream error"),
                    None,
                )
                .map_err(|e| SonloError::Audio(format!("speaker monitor build failed: {e}")))?;
            stream
                .play()
                .map_err(|e| SonloError::Audio(format!("speaker monitor play failed: {e}")))?;
            (
                Some(prod),
                Some(StreamingMonoResampler::new(mic_rate, spk_rate)),
                Some(stream),
            )
        } else {
            (None, None, None)
        };

        let mic_stream = mic_dev
            .build_input_stream(
                &mic_cfg.into(),
                move |data: &[f32], _| {
                    // Lock-free, allocation-free RT input callback
                    if mic_channels <= 1 {
                        for &x in data {
                            let _ = cap_prod.try_push(x);
                        }
                    } else {
                        for frame in data.chunks_exact(mic_channels) {
                            let _ = cap_prod.try_push(frame[0]);
                        }
                    }
                },
                |err| tracing::warn!(error = %err, "virtual mic capture error"),
                None,
            )
            .map_err(|e| SonloError::Audio(format!("virtual mic input stream failed: {e}")))?;
        mic_stream
            .play()
            .map_err(|e| SonloError::Audio(format!("virtual mic stream play failed: {e}")))?;

        // Open and start the hidden write endpoint directly via CoreAudio AudioDeviceID (TR24).
        let writer_ctx = Box::new(WriterCtx {
            samples: write_samples,
            cursor: AtomicUsize::new(0),
            done: AtomicBool::new(false),
        });
        let ctx_ptr = Box::into_raw(writer_ctx);
        let mut io_proc_id: AudioDeviceIOProcID = None;

        // SAFETY: `ctx_ptr` is a valid heap-allocated `WriterCtx` kept alive until after
        // `AudioDeviceDestroyIOProcID` completes below.
        let create_status = unsafe {
            AudioDeviceCreateIOProcID(
                writer_id,
                Some(hidden_writer_io_proc),
                ctx_ptr.cast::<c_void>(),
                ptr::from_mut(&mut io_proc_id),
            )
        };
        if create_status != 0 {
            // SAFETY: IOProc registration failed so `ctx_ptr` is exclusively owned here.
            unsafe { drop(Box::from_raw(ctx_ptr)) };
            return Err(SonloError::Audio(format!(
                "AudioDeviceCreateIOProcID on hidden writer (id={writer_id}) failed with OSStatus {create_status}"
            )));
        }

        // SAFETY: `io_proc_id` was just created for `writer_id` and `ctx_ptr` remains alive.
        let start_status = unsafe { AudioDeviceStart(writer_id, io_proc_id) };
        if start_status != 0 {
            // SAFETY: Start failed, so we destroy the IOProc before reclaiming `ctx_ptr`.
            unsafe {
                let _ = AudioDeviceDestroyIOProcID(writer_id, io_proc_id);
                drop(Box::from_raw(ctx_ptr));
            }
            return Err(SonloError::Audio(format!(
                "AudioDeviceStart on hidden writer (id={writer_id}) failed with OSStatus {start_status}"
            )));
        }

        let mut captured = Vec::<f32>::new();
        let mut scratch = Vec::<f32>::with_capacity(2048);
        let mut drain_captured = || {
            scratch.clear();
            while let Some(s) = cap_cons.try_pop() {
                scratch.push(s);
            }
            if scratch.is_empty() {
                return;
            }
            captured.extend_from_slice(&scratch);
            if let (Some(prod), Some(rs)) = (monitor_prod.as_mut(), monitor_resampler.as_mut()) {
                let out = rs.push(&scratch);
                for s in out {
                    let _ = prod.try_push(s);
                }
            }
        };

        let duration_ms =
            ((written_mono_samples as u64 * 1000) / u64::from(driver_rate.max(1))) + 400;
        let wait_start = std::time::Instant::now();
        // SAFETY: `ctx_ptr` remains alive until freed below and `done` is an `AtomicBool`.
        while !unsafe { (*ctx_ptr).done.load(Ordering::Acquire) }
            && wait_start.elapsed() < Duration::from_millis(duration_ms + 2000)
        {
            drain_captured();
            std::thread::sleep(Duration::from_millis(10));
        }
        // Let the hidden writer continue feeding zeros briefly so BlackHole's internal ring
        // flushes the final audio frames completely into the visible virtual mic capture stream.
        let flush_start = std::time::Instant::now();
        while flush_start.elapsed() < Duration::from_millis(350) {
            drain_captured();
            std::thread::sleep(Duration::from_millis(10));
        }

        // SAFETY: Stop and destroy the IOProc first so CoreAudio invokes no further callbacks
        // referencing `ctx_ptr`, then reclaim `ctx_ptr`.
        unsafe {
            let _ = AudioDeviceStop(writer_id, io_proc_id);
            let _ = AudioDeviceDestroyIOProcID(writer_id, io_proc_id);
            drop(Box::from_raw(ctx_ptr));
        }
        drop(mic_stream);
        drain_captured();

        if let (Some(prod), Some(rs)) = (monitor_prod.as_mut(), monitor_resampler.as_mut()) {
            for s in rs.flush() {
                let _ = prod.try_push(s);
            }
        }

        // Drain the test-mode speaker monitor ring buffer completely before closing speakers
        // so the last syllable is never cut off by early stream teardown.
        if let Some(prod) = &monitor_prod {
            let drain_start = std::time::Instant::now();
            while drain_start.elapsed() < Duration::from_secs(3) {
                if prod.occupied_len() == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            // Allow CoreAudio output hardware buffer to finish rendering the final frames.
            std::thread::sleep(Duration::from_millis(250));
        }
        drop(monitor_stream);

        let captured_peak = captured.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
        let captured_rms = if captured.is_empty() {
            0.0
        } else {
            (captured.iter().map(|s| s * s).sum::<f32>() / captured.len() as f32).sqrt()
        };
        let non_zero_loopback = captured_peak > 0.01 && captured_rms > 0.002;

        Ok(LoopbackVerificationReport {
            inspection,
            driver_sample_rate: driver_rate,
            written_mono_samples,
            captured_mono_samples: captured.len(),
            captured_rms,
            captured_peak,
            non_zero_loopback,
            monitored_to_speakers: monitor_speakers,
        })
    }

    struct StreamWriterCtx {
        cons: ringbuf::HeapCons<f32>,
        flush_epoch: Arc<AtomicU64>,
        seen_flush_epoch: u64,
        draining: Arc<AtomicBool>,
        jitter_gate: JitterPlaybackGate,
        underruns: Arc<AtomicUsize>,
        fade_samples: usize,
        last_sample: f32,
    }

    unsafe extern "C" fn stream_writer_io_proc(
        _in_device: AudioDeviceID,
        _in_now: *const AudioTimeStamp,
        _in_input_data: *const AudioBufferList,
        _in_input_time: *const AudioTimeStamp,
        out_output_data: *mut AudioBufferList,
        _in_output_time: *const AudioTimeStamp,
        in_client_data: *mut c_void,
    ) -> OSStatus {
        if out_output_data.is_null()
            || in_client_data.is_null()
            || (out_output_data as usize) % std::mem::align_of::<AudioBufferList>() != 0
        {
            return 0;
        }
        // SAFETY: CoreAudio serializes invocations of a single IOProc; `in_client_data` points
        // to the `StreamWriterCtx` owned by `LiveHalWriter` (freed only in `Drop` after stop +
        // destroy), and `out_output_data` is a valid aligned CoreAudio-owned `AudioBufferList`.
        // Raw pointer projection avoids constructing `&mut AudioBufferList` over the flexible array.
        let (ctx, buffers) = unsafe {
            let ctx = &mut *in_client_data.cast::<StreamWriterCtx>();
            let num_bufs = ptr::addr_of!((*out_output_data).mNumberBuffers).read() as usize;
            let bufs_ptr = ptr::addr_of_mut!((*out_output_data).mBuffers).cast::<AudioBuffer>();
            let buffers = if num_bufs == 0 {
                &mut []
            } else {
                std::slice::from_raw_parts_mut(bufs_ptr, num_bufs)
            };
            (ctx, buffers)
        };
        let cur_epoch = ctx.flush_epoch.load(Ordering::Acquire);
        if cur_epoch != ctx.seen_flush_epoch {
            ctx.seen_flush_epoch = cur_epoch;
            while ctx.cons.try_pop().is_some() {}
            ctx.jitter_gate.reset();
            ctx.last_sample = 0.0;
        }

        if buffers.is_empty() {
            return 0;
        }

        let draining = ctx.draining.load(Ordering::Acquire);

        if buffers.len() == 1 {
            let b = &mut buffers[0];
            let b_floats = (b.mDataByteSize as usize) / std::mem::size_of::<f32>();
            if b.mData.is_null()
                || (b.mData as usize) % std::mem::align_of::<f32>() != 0
                || b_floats == 0
            {
                return 0;
            }
            let ch = (b.mNumberChannels as usize).max(1);
            let total_frames = b_floats.div_ceil(ch);
            let mut puller = CallbackUnderrunPuller::begin(
                ctx.cons.occupied_len(),
                draining,
                total_frames,
                ctx.fade_samples,
                ctx.last_sample,
                &mut ctx.jitter_gate,
                &ctx.underruns,
            );
            // SAFETY: `b.mData` is verified non-null and `f32`-aligned, and CoreAudio grants
            // writable access to `b_floats` `f32` samples for this IOProc.
            let slice = unsafe { std::slice::from_raw_parts_mut(b.mData.cast::<f32>(), b_floats) };
            for (frame_idx, frame) in slice.chunks_mut(ch).enumerate() {
                let s = puller.next_sample(
                    total_frames - frame_idx,
                    &mut ctx.cons,
                    &mut ctx.last_sample,
                    &mut ctx.jitter_gate,
                    &ctx.underruns,
                );
                for slot in frame.iter_mut() {
                    *slot = s;
                }
            }
        } else {
            // Compute max valid frame count across all non-null, aligned, non-empty buffers.
            let mut max_frames = 0usize;
            for b in buffers.iter() {
                let b_floats = (b.mDataByteSize as usize) / std::mem::size_of::<f32>();
                if b.mData.is_null()
                    || (b.mData as usize) % std::mem::align_of::<f32>() != 0
                    || b_floats == 0
                {
                    continue;
                }
                let ch = (b.mNumberChannels as usize).max(1);
                max_frames = max_frames.max(b_floats.div_ceil(ch));
            }
            if max_frames == 0 {
                return 0;
            }

            let mut puller = CallbackUnderrunPuller::begin(
                ctx.cons.occupied_len(),
                draining,
                max_frames,
                ctx.fade_samples,
                ctx.last_sample,
                &mut ctx.jitter_gate,
                &ctx.underruns,
            );

            for frame_idx in 0..max_frames {
                let s = puller.next_sample(
                    max_frames - frame_idx,
                    &mut ctx.cons,
                    &mut ctx.last_sample,
                    &mut ctx.jitter_gate,
                    &ctx.underruns,
                );
                for b in buffers.iter_mut() {
                    let b_floats = (b.mDataByteSize as usize) / std::mem::size_of::<f32>();
                    if b.mData.is_null()
                        || (b.mData as usize) % std::mem::align_of::<f32>() != 0
                        || b_floats == 0
                    {
                        continue;
                    }
                    let ch = (b.mNumberChannels as usize).max(1);
                    let base = frame_idx.saturating_mul(ch);
                    if base >= b_floats {
                        continue;
                    }
                    let end = base.saturating_add(ch).min(b_floats);
                    // SAFETY: `b.mData` is verified non-null and `f32`-aligned, and `end <= b_floats`
                    // keeps every write strictly inside this buffer's own `mDataByteSize`.
                    let slice =
                        unsafe { std::slice::from_raw_parts_mut(b.mData.cast::<f32>(), b_floats) };
                    for slot in &mut slice[base..end] {
                        *slot = s;
                    }
                }
            }
        }
        0
    }

    pub struct LiveHalWriter {
        writer_id: AudioDeviceID,
        io_proc_id: AudioDeviceIOProcID,
        ctx_ptr: *mut StreamWriterCtx,
    }

    impl LiveHalWriter {
        pub fn start(
            writer_id: AudioDeviceID,
            sample_rate: u32,
            cons: ringbuf::HeapCons<f32>,
            flush_epoch: Arc<AtomicU64>,
            draining: Arc<AtomicBool>,
            underruns: Arc<AtomicUsize>,
        ) -> Result<Self, SonloError> {
            verify_output_float32_format(writer_id)?;
            let seen_flush_epoch = flush_epoch.load(Ordering::Acquire);
            let ctx_ptr = Box::into_raw(Box::new(StreamWriterCtx {
                cons,
                flush_epoch,
                seen_flush_epoch,
                draining,
                jitter_gate: JitterPlaybackGate::for_sample_rate(sample_rate),
                underruns,
                fade_samples: fade_samples_for_rate(sample_rate),
                last_sample: 0.0,
            }));
            let mut io_proc_id: AudioDeviceIOProcID = None;
            // SAFETY: `ctx_ptr` is a valid heap allocation kept alive until `LiveHalWriter::drop`.
            let status = unsafe {
                AudioDeviceCreateIOProcID(
                    writer_id,
                    Some(stream_writer_io_proc),
                    ctx_ptr.cast::<c_void>(),
                    ptr::from_mut(&mut io_proc_id),
                )
            };
            if status != 0 {
                // SAFETY: Registration failed so `ctx_ptr` has no external readers.
                unsafe { drop(Box::from_raw(ctx_ptr)) };
                return Err(SonloError::Audio(format!(
                    "LiveHalWriter AudioDeviceCreateIOProcID failed: OSStatus {status}"
                )));
            }
            // SAFETY: `io_proc_id` was registered for `writer_id` with live `ctx_ptr`.
            let start_status = unsafe { AudioDeviceStart(writer_id, io_proc_id) };
            if start_status != 0 {
                // SAFETY: Start failed; destroy the IOProc before reclaiming `ctx_ptr`.
                unsafe {
                    let _ = AudioDeviceDestroyIOProcID(writer_id, io_proc_id);
                    drop(Box::from_raw(ctx_ptr));
                }
                return Err(SonloError::Audio(format!(
                    "LiveHalWriter AudioDeviceStart failed: OSStatus {start_status}"
                )));
            }
            Ok(Self {
                writer_id,
                io_proc_id,
                ctx_ptr,
            })
        }
    }

    impl Drop for LiveHalWriter {
        fn drop(&mut self) {
            // SAFETY: Stopping and destroying the IOProc ensures CoreAudio finishes all
            // callbacks before reclaiming `self.ctx_ptr`.
            unsafe {
                let _ = AudioDeviceStop(self.writer_id, self.io_proc_id);
                let _ = AudioDeviceDestroyIOProcID(self.writer_id, self.io_proc_id);
                drop(Box::from_raw(self.ctx_ptr));
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod macos_hal {
    use super::*;

    pub fn inspect(manifest: &DeviceManifest) -> VirtualMicDriverInspection {
        VirtualMicDriverInspection {
            visible_mic_uid: manifest.main_device_uid.clone(),
            hidden_writer_uid: manifest.mirror_device_uid.clone(),
            visible_mic_in_public_list: false,
            hidden_writer_excluded_from_public_list: true,
            visible_mic_device_id: None,
            visible_mic_input_channels: 0,
            visible_mic_output_channels: 0,
            hidden_writer_device_id: None,
            hidden_writer_input_channels: 0,
            hidden_writer_output_channels: 0,
            hidden_writer_sample_rate: None,
            default_input_uid: None,
            default_output_uid: None,
            default_hijacked: false,
            tr24_isolation_passed: false,
        }
    }

    pub fn run_loopback(
        _manifest: &DeviceManifest,
        _input_mono: &[f32],
        _input_sample_rate: u32,
        _monitor_speakers: bool,
    ) -> Result<LoopbackVerificationReport, SonloError> {
        Err(SonloError::Audio(
            "CoreAudio virtual mic loopback is only supported on macOS".into(),
        ))
    }
}

pub fn inspect_virtual_mic_driver(manifest: &DeviceManifest) -> VirtualMicDriverInspection {
    macos_hal::inspect(manifest)
}

pub fn run_virtual_mic_loopback(
    manifest: &DeviceManifest,
    input_mono: &[f32],
    input_sample_rate: u32,
    monitor_speakers: bool,
) -> Result<LoopbackVerificationReport, SonloError> {
    macos_hal::run_loopback(manifest, input_mono, input_sample_rate, monitor_speakers)
}

/// Runtime telemetry snapshot of a live `StreamingVirtualMicPipeline`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamingPipelineStats {
    pub route: String,
    pub output_sample_rate: u32,
    pub pushed_output_samples: usize,
    pub output_underruns: usize,
    pub loopback_captured_samples: usize,
    pub loopback_peak: f32,
}

/// Real-time continuous streaming output pipeline for interactive CLI PTT simulation and Phase 1:
/// - Streams 24 kHz translated PCM (or 48 kHz passthrough PCM) into hidden `Sonlo Virtual Mic Writer`
///   via a stateful anti-aliased `StreamingMonoResampler` and 120 ms `JitterPlaybackGate` pre-buffer
/// - Optionally captures loopback audio from visible read-only `Sonlo Virtual Mic` and monitors it
///   live on the default speakers (`monitor_speakers = true`) via lock-free SPSC rings + background
///   anti-aliased resampler pump thread (zero mutex locks / zero resampling in `CoreAudio` RT callbacks)
/// - Supports instant safety cutoff (`flush_barge_in`) and zero-cutoff tail draining.
pub struct StreamingVirtualMicPipeline {
    route: String,
    output_sample_rate: u32,
    out_prod: Option<Arc<Mutex<ringbuf::HeapProd<f32>>>>,
    out_resampler: Mutex<Option<StreamingMonoResampler>>,
    flush_epoch: Arc<AtomicU64>,
    turn_draining: Arc<AtomicBool>,
    output_underruns: Arc<AtomicUsize>,
    pushed_samples: Arc<AtomicUsize>,
    loopback_captured_samples: Arc<AtomicUsize>,
    loopback_peak_bits: Arc<std::sync::atomic::AtomicU32>,
    monitor_pending_samples: Arc<AtomicUsize>,
    monitor_pump_stop: Arc<AtomicBool>,
    monitor_pump_thread: Option<std::thread::JoinHandle<()>>,
    _mic_stream: Option<cpal::Stream>,
    _monitor_stream: Option<cpal::Stream>,
    _direct_speaker_stream: Option<cpal::Stream>,
    #[cfg(target_os = "macos")]
    _hal_writer: Option<macos_hal::LiveHalWriter>,
}

impl Drop for StreamingVirtualMicPipeline {
    fn drop(&mut self) {
        self.monitor_pump_stop.store(true, Ordering::Release);
        if let Some(handle) = self.monitor_pump_thread.take() {
            let _ = handle.join();
        }
    }
}

// `cpal::Stream` is `!Send` on some platforms, so we keep `StreamingVirtualMicPipeline`
// owned by the CLI main thread / dedicated audio thread; `push_*` can be called via handle.
impl StreamingVirtualMicPipeline {
    pub fn start(
        manifest: &DeviceManifest,
        monitor_speakers: bool,
        force_sink_only: bool,
    ) -> Result<Self, SonloError> {
        let flush_epoch = Arc::new(AtomicU64::new(0));
        let turn_draining = Arc::new(AtomicBool::new(false));
        let output_underruns = Arc::new(AtomicUsize::new(0));
        let pushed_samples = Arc::new(AtomicUsize::new(0));
        let loopback_captured_samples = Arc::new(AtomicUsize::new(0));
        let loopback_peak_bits = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let monitor_pending_samples = Arc::new(AtomicUsize::new(0));
        let monitor_pump_stop = Arc::new(AtomicBool::new(false));

        if force_sink_only {
            return Ok(Self {
                route: "sink_only (offline mock)".into(),
                output_sample_rate: 48_000,
                out_prod: None,
                out_resampler: Mutex::new(None),
                flush_epoch,
                turn_draining,
                output_underruns,
                pushed_samples,
                loopback_captured_samples,
                loopback_peak_bits,
                monitor_pending_samples,
                monitor_pump_stop,
                monitor_pump_thread: None,
                _mic_stream: None,
                _monitor_stream: None,
                _direct_speaker_stream: None,
                #[cfg(target_os = "macos")]
                _hal_writer: None,
            });
        }

        #[cfg(target_os = "macos")]
        {
            let inspection = macos_hal::inspect(manifest);
            if inspection.tr24_isolation_passed {
                if let Some(writer_id) = inspection.hidden_writer_device_id {
                    let driver_rate = inspection.hidden_writer_sample_rate.unwrap_or(48_000);
                    let rb = HeapRb::<f32>::new((driver_rate as usize) * 24);
                    let (prod, cons) = rb.split();
                    let hal_writer = macos_hal::LiveHalWriter::start(
                        writer_id,
                        driver_rate,
                        cons,
                        Arc::clone(&flush_epoch),
                        Arc::clone(&turn_draining),
                        Arc::clone(&output_underruns),
                    )?;

                    // Open visible read-only Sonlo Virtual Mic to verify live loopback and
                    // optionally forward captured samples to default speakers in real time
                    // via 100% lock-free SPSC rings + background anti-aliased resampler thread.
                    let host = cpal::default_host();
                    let mic_dev = host.input_devices().ok().and_then(|mut it| {
                        it.find(|d| {
                            d.name().ok().as_deref() == Some(manifest.visible_device_name.as_str())
                        })
                    });

                    let mut monitor_stream: Option<cpal::Stream> = None;
                    let mut monitor_pump_thread: Option<std::thread::JoinHandle<()>> = None;
                    let mut mic_to_pump_prod: Option<ringbuf::HeapProd<f32>> = None;
                    let mut pending_pump_args: Option<(
                        u32,
                        u32,
                        ringbuf::HeapCons<f32>,
                        ringbuf::HeapProd<f32>,
                    )> = None;

                    let mic_stream = if let Some(mdev) = mic_dev {
                        let mcfg = mdev.default_input_config().map_err(|e| {
                            SonloError::Audio(format!("virtual mic input config failed: {e}"))
                        })?;
                        let mic_channels = (mcfg.channels() as usize).max(1);
                        let mic_rate =
                            validate_sample_rate(mcfg.sample_rate().0, "virtual mic input")?;

                        if monitor_speakers {
                            if let Some(spk) = host.default_output_device() {
                                let spk_cfg = spk.default_output_config().map_err(|e| {
                                    SonloError::Audio(format!("default_output_config failed: {e}"))
                                })?;
                                let spk_channels = (spk_cfg.channels() as usize).max(1);
                                let spk_rate = validate_sample_rate(
                                    spk_cfg.sample_rate().0,
                                    "speaker monitor output",
                                )?;

                                // Stage 1 SPSC: virtual mic RT callback -> pump thread
                                let stage1 = HeapRb::<f32>::new((mic_rate as usize) * 8);
                                let (s1_prod, s1_cons) = stage1.split();
                                // Stage 2 SPSC: pump thread -> speaker RT callback
                                let stage2 = HeapRb::<f32>::new((spk_rate as usize) * 24);
                                let (s2_prod, mut s2_cons) = stage2.split();

                                let mflush_spk = Arc::clone(&flush_epoch);
                                let mut seen_mflush_spk = mflush_spk.load(Ordering::Acquire);
                                let stream = spk
                                    .build_output_stream(
                                        &spk_cfg.into(),
                                        move |buf: &mut [f32], _| {
                                            let cur_epoch = mflush_spk.load(Ordering::Acquire);
                                            if cur_epoch != seen_mflush_spk {
                                                seen_mflush_spk = cur_epoch;
                                                while s2_cons.try_pop().is_some() {}
                                            }
                                            for frame in buf.chunks_mut(spk_channels) {
                                                let s = s2_cons.try_pop().unwrap_or(0.0);
                                                for ch in frame.iter_mut() {
                                                    *ch = s;
                                                }
                                            }
                                        },
                                        |err| tracing::warn!(error = %err, "live speaker monitor error"),
                                        None,
                                    )
                                    .map_err(|e| {
                                        SonloError::Audio(format!(
                                            "speaker monitor build failed: {e}"
                                        ))
                                    })?;
                                stream.play().map_err(|e| {
                                    SonloError::Audio(format!("speaker monitor play failed: {e}"))
                                })?;

                                mic_to_pump_prod = Some(s1_prod);
                                monitor_stream = Some(stream);
                                pending_pump_args = Some((mic_rate, spk_rate, s1_cons, s2_prod));
                            }
                        }

                        // Build and start `mic_stream` BEFORE spawning `monitor_pump_thread` so
                        // any early failure here cannot leak a detached background thread.
                        let cap_count = Arc::clone(&loopback_captured_samples);
                        let peak_bits = Arc::clone(&loopback_peak_bits);
                        let s = mdev
                            .build_input_stream(
                                &mcfg.into(),
                                move |data: &[f32], _| {
                                    // Lock-free, allocation-free RT callback!
                                    let mut frames = 0usize;
                                    let mut local_peak = 0.0_f32;
                                    if mic_channels <= 1 {
                                        frames = data.len();
                                        for &x in data {
                                            let a = x.abs();
                                            if a > local_peak {
                                                local_peak = a;
                                            }
                                            if let Some(ref mut p) = mic_to_pump_prod {
                                                let _ = p.try_push(x);
                                            }
                                        }
                                    } else {
                                        for frame in data.chunks_exact(mic_channels) {
                                            let x = frame[0];
                                            frames += 1;
                                            let a = x.abs();
                                            if a > local_peak {
                                                local_peak = a;
                                            }
                                            if let Some(ref mut p) = mic_to_pump_prod {
                                                let _ = p.try_push(x);
                                            }
                                        }
                                    }
                                    cap_count.fetch_add(frames, Ordering::Relaxed);
                                    let mut cur = f32::from_bits(peak_bits.load(Ordering::Relaxed));
                                    while local_peak > cur {
                                        match peak_bits.compare_exchange_weak(
                                            cur.to_bits(),
                                            local_peak.to_bits(),
                                            Ordering::Relaxed,
                                            Ordering::Relaxed,
                                        ) {
                                            Ok(_) => break,
                                            Err(actual) => cur = f32::from_bits(actual),
                                        }
                                    }
                                },
                                |err| tracing::warn!(error = %err, "virtual mic capture error"),
                                None,
                            )
                            .map_err(|e| {
                                SonloError::Audio(format!("virtual mic stream build failed: {e}"))
                            })?;
                        s.play().map_err(|e| {
                            SonloError::Audio(format!("virtual mic stream play failed: {e}"))
                        })?;

                        if let Some((mic_rate, spk_rate, mut s1_cons, mut s2_prod)) =
                            pending_pump_args.take()
                        {
                            // Background pump thread handles stateful anti-aliased resampling
                            // (e.g. Virtual Mic 48 kHz -> AirPods HFP 24 kHz) completely off
                            // CoreAudio's real-time threads.
                            let stop_flag = Arc::clone(&monitor_pump_stop);
                            let flush_pump = Arc::clone(&flush_epoch);
                            let pending_counter = Arc::clone(&monitor_pending_samples);
                            let handle = std::thread::Builder::new()
                                .name("sonlo-spk-monitor-pump".into())
                                .spawn(move || {
                                    let mut rs = StreamingMonoResampler::new(mic_rate, spk_rate);
                                    let mut seen_epoch = flush_pump.load(Ordering::Acquire);
                                    let mut scratch = Vec::<f32>::with_capacity(2048);
                                    while !stop_flag.load(Ordering::Acquire) {
                                        let cur_epoch = flush_pump.load(Ordering::Acquire);
                                        if cur_epoch != seen_epoch {
                                            seen_epoch = cur_epoch;
                                            while s1_cons.try_pop().is_some() {}
                                            rs.reset();
                                            pending_counter.store(0, Ordering::Relaxed);
                                        }
                                        scratch.clear();
                                        while let Some(sample) = s1_cons.try_pop() {
                                            scratch.push(sample);
                                            if scratch.len() >= 2048 {
                                                break;
                                            }
                                        }
                                        if scratch.is_empty() {
                                            std::thread::sleep(Duration::from_millis(4));
                                        } else {
                                            let epoch_before = seen_epoch;
                                            let out = rs.push(&scratch);
                                            // Re-check flush epoch before pushing resampled audio
                                            // into stage 2 so barge-in flushed samples never leak.
                                            let epoch_after = flush_pump.load(Ordering::Acquire);
                                            if epoch_after != epoch_before {
                                                seen_epoch = epoch_after;
                                                while s1_cons.try_pop().is_some() {}
                                                rs.reset();
                                                pending_counter.store(0, Ordering::Relaxed);
                                                continue;
                                            }
                                            for sample in out {
                                                let _ = s2_prod.try_push(sample);
                                            }
                                        }
                                        pending_counter.store(
                                            s1_cons.occupied_len() + s2_prod.occupied_len(),
                                            Ordering::Relaxed,
                                        );
                                    }
                                })
                                .map_err(|e| {
                                    SonloError::Audio(format!(
                                        "failed to spawn speaker monitor pump thread: {e}"
                                    ))
                                })?;
                            monitor_pump_thread = Some(handle);
                        }
                        Some(s)
                    } else {
                        None
                    };

                    let route = if monitor_stream.is_some() {
                        "sonlo_ai_live_24k -> SonloVirtualMic_Writer -> SonloVirtualMic -> default_speakers"
                    } else {
                        "sonlo_ai_live_24k -> SonloVirtualMic_Writer -> SonloVirtualMic"
                    };

                    return Ok(Self {
                        route: route.into(),
                        output_sample_rate: driver_rate,
                        out_prod: Some(Arc::new(Mutex::new(prod))),
                        out_resampler: Mutex::new(None),
                        flush_epoch,
                        turn_draining,
                        output_underruns,
                        pushed_samples,
                        loopback_captured_samples,
                        loopback_peak_bits,
                        monitor_pending_samples,
                        monitor_pump_stop,
                        monitor_pump_thread,
                        _mic_stream: mic_stream,
                        _monitor_stream: monitor_stream,
                        _direct_speaker_stream: None,
                        _hal_writer: Some(hal_writer),
                    });
                }
            }
        }

        // Fallback when virtual mic driver is unavailable: direct speakers if monitor_speakers=true.
        if monitor_speakers {
            let host = cpal::default_host();
            if let Some(spk) = host.default_output_device() {
                let spk_cfg = spk
                    .default_output_config()
                    .map_err(|e| SonloError::Audio(format!("default_output_config failed: {e}")))?;
                let spk_channels = (spk_cfg.channels() as usize).max(1);
                let spk_rate =
                    validate_sample_rate(spk_cfg.sample_rate().0, "direct speaker output")?;
                let rb = HeapRb::<f32>::new((spk_rate as usize) * 24);
                let (prod, mut cons) = rb.split();
                let flush_cb = Arc::clone(&flush_epoch);
                let drain_cb = Arc::clone(&turn_draining);
                let underruns_cb = Arc::clone(&output_underruns);
                let mut seen_flush = flush_cb.load(Ordering::Acquire);
                let mut jitter_gate = JitterPlaybackGate::for_sample_rate(spk_rate);
                let fade_samples = fade_samples_for_rate(spk_rate);
                let mut last_sample = 0.0_f32;
                let stream = spk
                    .build_output_stream(
                        &spk_cfg.into(),
                        move |buf: &mut [f32], _| {
                            let cur_epoch = flush_cb.load(Ordering::Acquire);
                            if cur_epoch != seen_flush {
                                seen_flush = cur_epoch;
                                while cons.try_pop().is_some() {}
                                jitter_gate.reset();
                                last_sample = 0.0;
                            }
                            let total_frames = buf.len().div_ceil(spk_channels);
                            let draining = drain_cb.load(Ordering::Acquire);
                            let mut puller = CallbackUnderrunPuller::begin(
                                cons.occupied_len(),
                                draining,
                                total_frames,
                                fade_samples,
                                last_sample,
                                &mut jitter_gate,
                                &underruns_cb,
                            );
                            for (frame_idx, frame) in buf.chunks_mut(spk_channels).enumerate() {
                                let s = puller.next_sample(
                                    total_frames - frame_idx,
                                    &mut cons,
                                    &mut last_sample,
                                    &mut jitter_gate,
                                    &underruns_cb,
                                );
                                for ch in frame.iter_mut() {
                                    *ch = s;
                                }
                            }
                        },
                        |err| tracing::warn!(error = %err, "direct speaker stream error"),
                        None,
                    )
                    .map_err(|e| SonloError::Audio(format!("direct speaker build failed: {e}")))?;
                stream
                    .play()
                    .map_err(|e| SonloError::Audio(format!("direct speaker play failed: {e}")))?;
                return Ok(Self {
                    route: "sonlo_ai_live_24k -> default_speakers (direct fallback)".into(),
                    output_sample_rate: spk_rate,
                    out_prod: Some(Arc::new(Mutex::new(prod))),
                    out_resampler: Mutex::new(None),
                    flush_epoch,
                    turn_draining,
                    output_underruns,
                    pushed_samples,
                    loopback_captured_samples,
                    loopback_peak_bits,
                    monitor_pending_samples,
                    monitor_pump_stop,
                    monitor_pump_thread: None,
                    _mic_stream: None,
                    _monitor_stream: None,
                    _direct_speaker_stream: Some(stream),
                    #[cfg(target_os = "macos")]
                    _hal_writer: None,
                });
            }
        }

        Ok(Self {
            route: "sink_only (no virtual mic or speaker)".into(),
            output_sample_rate: 48_000,
            out_prod: None,
            out_resampler: Mutex::new(None),
            flush_epoch,
            turn_draining,
            output_underruns,
            pushed_samples,
            loopback_captured_samples,
            loopback_peak_bits,
            monitor_pending_samples,
            monitor_pump_stop,
            monitor_pump_thread: None,
            _mic_stream: None,
            _monitor_stream: None,
            _direct_speaker_stream: None,
            #[cfg(target_os = "macos")]
            _hal_writer: None,
        })
    }

    pub fn route(&self) -> &str {
        &self.route
    }

    pub fn push_pcm24k_mono(&self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        let f32_samples = pcm16_to_f32(samples);
        self.push_f32_mono(&f32_samples, 24_000);
    }

    pub fn push_f32_mono(&self, samples: &[f32], src_rate: u32) {
        if samples.is_empty() {
            return;
        }
        // Capture flush epoch BEFORE resampling so any concurrent `flush_barge_in` invalidates
        // this in-flight resampled chunk before it can be pushed into `out_prod`.
        let epoch = self.flush_epoch.load(Ordering::Acquire);
        let resampled = if src_rate == self.output_sample_rate {
            samples.to_vec()
        } else if let Ok(mut rs_guard) = self.out_resampler.lock() {
            let rs = rs_guard.get_or_insert_with(|| {
                StreamingMonoResampler::new(src_rate, self.output_sample_rate)
            });
            if rs.src_rate() != src_rate || rs.dst_rate() != self.output_sample_rate {
                *rs = StreamingMonoResampler::new(src_rate, self.output_sample_rate);
            }
            rs.push(samples)
        } else {
            resample_linear_mono(samples, src_rate, self.output_sample_rate)
        };
        if resampled.is_empty() {
            return;
        }
        if let Some(prod) = &self.out_prod {
            if let Ok(mut guard) = prod.lock() {
                if self.flush_epoch.load(Ordering::Acquire) != epoch {
                    return;
                }
                // Active audio is streaming: keep jitter gate armed for cold starts (does not
                // pause already-primed playback).
                self.turn_draining.store(false, Ordering::Release);
                self.pushed_samples
                    .fetch_add(resampled.len(), Ordering::Relaxed);
                for s in resampled {
                    let _ = guard.try_push(s);
                }
            }
        } else if self.flush_epoch.load(Ordering::Acquire) == epoch {
            self.turn_draining.store(false, Ordering::Release);
            self.pushed_samples
                .fetch_add(resampled.len(), Ordering::Relaxed);
        }
    }

    /// Signals that the current utterance has no more incoming chunks so even short (<120 ms)
    /// utterances and final tails release immediately through `JitterPlaybackGate`.
    pub fn mark_turn_draining(&self) {
        self.turn_draining.store(true, Ordering::Release);
    }

    /// Flushes residual resampler tail at turn boundary and appends a short silence separator
    /// (in ms) into the FIFO output buffer so sequential turns sound natural and crisp.
    pub fn finish_turn_boundary(&self, pause_ms: u32) {
        let epoch = self.flush_epoch.load(Ordering::Acquire);
        let mut flushed = Vec::new();
        if let Ok(mut rs_guard) = self.out_resampler.lock() {
            if let Some(rs) = rs_guard.as_mut() {
                flushed = rs.flush();
            }
        }
        let pause_samples = (self.output_sample_rate as usize * pause_ms as usize) / 1000;
        let total_len = flushed.len() + pause_samples;
        if let Some(prod) = &self.out_prod {
            if let Ok(mut guard) = prod.lock() {
                if self.flush_epoch.load(Ordering::Acquire) != epoch {
                    return;
                }
                if total_len > 0 {
                    self.pushed_samples.fetch_add(total_len, Ordering::Relaxed);
                    for s in flushed {
                        let _ = guard.try_push(s);
                    }
                    for _ in 0..pause_samples {
                        let _ = guard.try_push(0.0);
                    }
                }
                // Release jitter pre-buffer immediately in case this was a short utterance (<120 ms).
                self.turn_draining.store(true, Ordering::Release);
            }
        } else if self.flush_epoch.load(Ordering::Acquire) == epoch {
            if total_len > 0 {
                self.pushed_samples.fetch_add(total_len, Ordering::Relaxed);
            }
            self.turn_draining.store(true, Ordering::Release);
        }
    }

    /// Instant safety cutoff (TR19): bumps monotonic `flush_epoch` while serialized against
    /// `out_prod` so EVERY output consumer (HAL writer, speaker monitor, direct speaker fallback)
    /// independently discards queued audio and no in-flight `push_f32_mono` / `finish_turn_boundary`
    /// can race stale samples into the ring after the cutoff.
    pub fn flush_barge_in(&self) {
        if let Ok(mut rs_guard) = self.out_resampler.lock() {
            if let Some(rs) = rs_guard.as_mut() {
                rs.reset();
            }
        }
        if let Some(prod) = &self.out_prod {
            if let Ok(_guard) = prod.lock() {
                self.turn_draining.store(false, Ordering::Release);
                self.flush_epoch.fetch_add(1, Ordering::AcqRel);
                return;
            }
        }
        self.turn_draining.store(false, Ordering::Release);
        self.flush_epoch.fetch_add(1, Ordering::AcqRel);
    }

    /// Non-blocking query of remaining queued samples across HAL writer and speaker monitor.
    pub fn pending_output_samples(&self) -> usize {
        let out_rem = self
            .out_prod
            .as_ref()
            .and_then(|p| p.lock().ok().map(|g| g.occupied_len()))
            .unwrap_or(0);
        let mon_rem = self.monitor_pending_samples.load(Ordering::Relaxed);
        out_rem + mon_rem
    }

    /// Non-blocking check whether both virtual mic writer and speaker monitor rings are empty.
    pub fn is_drained(&self) -> bool {
        self.pending_output_samples() == 0
    }

    /// Waits for output and speaker monitor ring buffers to drain completely before stopping a turn.
    pub fn wait_for_drain(&self, max_wait: Duration) {
        self.mark_turn_draining();
        let start = std::time::Instant::now();
        while start.elapsed() < max_wait {
            if self.is_drained() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.out_prod.is_some() {
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    pub fn stats(&self) -> StreamingPipelineStats {
        StreamingPipelineStats {
            route: self.route.clone(),
            output_sample_rate: self.output_sample_rate,
            pushed_output_samples: self.pushed_samples.load(Ordering::Relaxed),
            output_underruns: self.output_underruns.load(Ordering::Relaxed),
            loopback_captured_samples: self.loopback_captured_samples.load(Ordering::Relaxed),
            loopback_peak: f32::from_bits(self.loopback_peak_bits.load(Ordering::Relaxed)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-AUD-002] [Audio Math Helpers]
    #[test]
    fn pcm16_to_f32_and_linear_resampler_handle_boundaries() {
        let converted = pcm16_to_f32(&[i16::MIN, 0, i16::MAX]);
        assert!((converted[0] - (-1.0)).abs() < 1e-6);
        assert_eq!(converted[1], 0.0);
        assert!((converted[2] - (32767.0 / 32768.0)).abs() < 1e-6);

        assert!(resample_linear_mono(&[], 24_000, 48_000).is_empty());
        assert!(resample_linear_mono(&[0.5, -0.5], 0, 48_000).is_empty());
        assert!(resample_linear_mono(&[0.5, -0.5], 24_000, 0).is_empty());

        let same = resample_linear_mono(&[0.25, -0.25, 0.75], 16_000, 16_000);
        assert_eq!(same, vec![0.25, -0.25, 0.75]);

        let upsampled = resample_linear_mono(&[0.0, 1.0], 24_000, 48_000);
        assert_eq!(upsampled.len(), 4);
        assert!((upsampled[0] - 0.0).abs() < 1e-6);
        assert!((upsampled[1] - 0.5).abs() < 1e-6);
        assert!((upsampled[2] - 1.0).abs() < 1e-6);
    }

    /// [TC-AUD-026] [TR20]
    #[test]
    fn callback_underrun_puller_detects_mid_callback_underrun_and_fades_smoothly() {
        let rb = HeapRb::<f32>::new(512);
        let (mut prod, mut cons) = rb.split();
        for _ in 0..100 {
            let _ = prod.try_push(1.0);
        }

        let mut gate = JitterPlaybackGate::with_thresholds(64, 64);
        let underruns = AtomicUsize::new(0);
        let mut last_sample = 0.0_f32;
        let total_frames = 256;
        let fade_samples = 32;

        let mut puller = CallbackUnderrunPuller::begin(
            cons.occupied_len(),
            false,
            total_frames,
            fade_samples,
            last_sample,
            &mut gate,
            &underruns,
        );
        assert!(gate.is_primed());

        let mut out = Vec::with_capacity(total_frames);
        for frame_idx in 0..total_frames {
            let s = puller.next_sample(
                total_frames - frame_idx,
                &mut cons,
                &mut last_sample,
                &mut gate,
                &underruns,
            );
            out.push(s);
        }

        assert_eq!(underruns.load(Ordering::Relaxed), 1);
        assert!(
            !gate.is_primed(),
            "mid-callback underrun must unprime JitterPlaybackGate"
        );
        assert!(out[..100].iter().all(|&v| (v - 1.0).abs() < 1e-6));
        // Fade region (frames 100..132) decreases monotonically to 0.0
        for w in out[100..132].windows(2) {
            assert!(w[0] > w[1], "fade must decrease monotonically: {w:?}");
        }
        assert!((out[131] - 0.0).abs() < 1e-6);
        assert!(out[132..].iter().all(|&v| v == 0.0));
    }
}
