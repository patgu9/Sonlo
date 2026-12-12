//! macOS `CoreAudio` HAL virtual microphone driver inspection, loopback verification, and
//! hidden writer `IOProc` streaming (`P0-4` / `TR24`).

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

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
    kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, kAudioObjectUnknown, AudioBuffer,
    AudioBufferList, AudioDeviceCreateIOProcID, AudioDeviceDestroyIOProcID, AudioDeviceID,
    AudioDeviceIOProcID, AudioDeviceStart, AudioDeviceStop, AudioObjectGetPropertyData,
    AudioObjectGetPropertyDataSize, AudioObjectPropertyAddress, AudioStreamBasicDescription,
    AudioTimeStamp,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use sonlo_core::types::{DeviceManifest, SonloError};

use crate::platform::{with_cpal_host, VirtualMicWriterBackend};
use crate::playback::{
    fade_samples_for_rate, resample_linear_mono, validate_sample_rate, CallbackUnderrunPuller,
    JitterPlaybackGate,
};
use crate::resampler::StreamingMonoResampler;
use crate::virtual_mic::{LoopbackVerificationReport, VirtualMicDriverInspection};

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

pub(crate) fn inspect(manifest: &DeviceManifest) -> VirtualMicDriverInspection {
    let public_uids: Vec<String> = list_public_device_ids()
        .into_iter()
        .filter_map(get_device_uid)
        .collect();

    let visible_mic_in_public_list = public_uids.iter().any(|u| u == &manifest.main_device_uid);
    let hidden_writer_excluded_from_public_list =
        !public_uids.iter().any(|u| u == &manifest.mirror_device_uid);

    let visible_mic_device_id = translate_uid_to_device(&manifest.main_device_uid);
    let hidden_writer_device_id = translate_uid_to_device(&manifest.mirror_device_uid);

    let (visible_mic_input_channels, visible_mic_output_channels) =
        visible_mic_device_id.map_or((0, 0), |id| {
            (
                get_channel_count(id, kAudioObjectPropertyScopeInput),
                get_channel_count(id, kAudioObjectPropertyScopeOutput),
            )
        });

    let (hidden_writer_input_channels, hidden_writer_output_channels, hidden_writer_sample_rate) =
        hidden_writer_device_id.map_or((0, 0, None), |id| {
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
            let slice = unsafe { std::slice::from_raw_parts_mut(b.mData.cast::<f32>(), b_floats) };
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

pub(crate) fn run_loopback(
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

    let visible_device_name = manifest.visible_device_name.clone();
    let (mic_dev, monitor_spk) = with_cpal_host(move |host| {
        let mic_dev = host
            .input_devices()
            .map_err(|e| SonloError::Audio(format!("input_devices failed: {e}")))?
            .find(|d| d.name().ok().as_deref() == Some(visible_device_name.as_str()))
            .ok_or_else(|| {
                SonloError::Audio(format!(
                    "visible virtual mic '{visible_device_name}' not found in cpal input devices"
                ))
            })?;
        let monitor_spk = if monitor_speakers {
            host.default_output_device()
        } else {
            None
        };
        Ok::<_, SonloError>((mic_dev, monitor_spk))
    })??;
    let mic_cfg = mic_dev
        .default_input_config()
        .map_err(|e| SonloError::Audio(format!("virtual mic default_input_config failed: {e}")))?;
    let mic_channels = (mic_cfg.channels() as usize).max(1);
    let mic_rate = validate_sample_rate(mic_cfg.sample_rate().0, "virtual mic input")?;

    let cap_rb = HeapRb::<f32>::new((mic_rate as usize) * 8);
    let (mut cap_prod, mut cap_cons) = cap_rb.split();

    let (mut monitor_prod, mut monitor_resampler, monitor_stream) = if monitor_speakers {
        let spk = monitor_spk
            .ok_or_else(|| SonloError::Audio("no default output speakers for monitor".into()))?;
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

    let duration_ms = ((written_mono_samples as u64 * 1000) / u64::from(driver_rate.max(1))) + 400;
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

pub(crate) struct LiveHalWriter {
    writer_id: AudioDeviceID,
    io_proc_id: AudioDeviceIOProcID,
    ctx_ptr: *mut StreamWriterCtx,
}

impl LiveHalWriter {
    pub(crate) fn start(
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

impl VirtualMicWriterBackend for LiveHalWriter {
    fn try_start(
        manifest: &DeviceManifest,
        flush_epoch: &Arc<AtomicU64>,
        draining: &Arc<AtomicBool>,
        underruns: &Arc<AtomicUsize>,
    ) -> Result<Option<(Self, u32, ringbuf::HeapProd<f32>)>, SonloError> {
        let inspection = inspect(manifest);
        if inspection.tr24_isolation_passed {
            if let Some(writer_id) = inspection.hidden_writer_device_id {
                let driver_rate = inspection.hidden_writer_sample_rate.unwrap_or(48_000);
                let rb = HeapRb::<f32>::new((driver_rate as usize) * 24);
                let (prod, cons) = rb.split();
                let writer = Self::start(
                    writer_id,
                    driver_rate,
                    cons,
                    Arc::clone(flush_epoch),
                    Arc::clone(draining),
                    Arc::clone(underruns),
                )?;
                return Ok(Some((writer, driver_rate, prod)));
            }
        }
        Ok(None)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::pcm16_to_f32;

    const SRC_RATE: u32 = 24_000;
    const DST_RATE: u32 = 48_000;
    const CALLBACK_FRAMES: usize = 480;
    const SINE_HZ: f64 = 200.0;
    const SINE_PEAK: f64 = 24_000.0;
    const NEAR_ZERO_EPS: f32 = 1e-4;
    const ACTIVE_EPS: f32 = 1e-3;

    #[repr(C)]
    struct TwoBufferList {
        m_number_buffers: u32,
        m_buffers: [AudioBuffer; 2],
    }

    fn make_test_ctx(
        cons: ringbuf::HeapCons<f32>,
        flush_epoch: Arc<AtomicU64>,
        draining: Arc<AtomicBool>,
        underruns: Arc<AtomicUsize>,
    ) -> StreamWriterCtx {
        let seen_flush_epoch = flush_epoch.load(Ordering::Acquire);
        StreamWriterCtx {
            cons,
            flush_epoch,
            seen_flush_epoch,
            draining,
            jitter_gate: JitterPlaybackGate::for_sample_rate(DST_RATE),
            underruns,
            fade_samples: fade_samples_for_rate(DST_RATE),
            last_sample: 0.0,
        }
    }

    fn invoke_interleaved_stereo_io_proc(ctx: &mut StreamWriterCtx, frames: usize) -> Vec<f32> {
        let mut stereo = vec![0.0_f32; frames * 2];
        let mut abl = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: 2,
                mDataByteSize: (stereo.len() * std::mem::size_of::<f32>()) as u32,
                mData: stereo.as_mut_ptr().cast::<c_void>(),
            }],
        };
        // SAFETY: `abl` is a properly aligned stack `AudioBufferList` backed by `stereo`, and
        // `ctx` is an exclusively borrowed `StreamWriterCtx` live for the call duration.
        let status = unsafe {
            stream_writer_io_proc(
                0,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::from_mut(&mut abl),
                ptr::null(),
                ptr::from_mut(ctx).cast::<c_void>(),
            )
        };
        assert_eq!(status, 0);
        let mut mono = Vec::with_capacity(frames);
        for pair in stereo.chunks_exact(2) {
            assert_eq!(pair[0], pair[1], "interleaved stereo channels must match");
            mono.push(pair[0]);
        }
        mono
    }

    fn invoke_non_interleaved_stereo_io_proc(ctx: &mut StreamWriterCtx, frames: usize) -> Vec<f32> {
        const {
            assert!(
                std::mem::offset_of!(TwoBufferList, m_buffers)
                    == std::mem::offset_of!(AudioBufferList, mBuffers)
            );
            assert!(
                std::mem::align_of::<TwoBufferList>() == std::mem::align_of::<AudioBufferList>()
            );
        }
        let mut left = vec![0.0_f32; frames];
        let mut right = vec![0.0_f32; frames];
        let mut abl = TwoBufferList {
            m_number_buffers: 2,
            m_buffers: [
                AudioBuffer {
                    mNumberChannels: 1,
                    mDataByteSize: (left.len() * std::mem::size_of::<f32>()) as u32,
                    mData: left.as_mut_ptr().cast::<c_void>(),
                },
                AudioBuffer {
                    mNumberChannels: 1,
                    mDataByteSize: (right.len() * std::mem::size_of::<f32>()) as u32,
                    mData: right.as_mut_ptr().cast::<c_void>(),
                },
            ],
        };
        // SAFETY: `TwoBufferList` has identical C layout and alignment to a 2-buffer
        // `AudioBufferList`, backed by `left` and `right` for the duration of the call.
        let status = unsafe {
            stream_writer_io_proc(
                0,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::from_mut(&mut abl).cast::<AudioBufferList>(),
                ptr::null(),
                ptr::from_mut(ctx).cast::<c_void>(),
            )
        };
        assert_eq!(status, 0);
        assert_eq!(left, right, "non-interleaved stereo channels must match");
        left
    }

    fn run_paced_io_proc(non_interleaved: bool) {
        let layout_name = if non_interleaved {
            "hal_non_interleaved"
        } else {
            "hal_interleaved"
        };
        let rb = HeapRb::<f32>::new((DST_RATE as usize) * 8);
        let (mut prod, cons) = rb.split();
        let flush_epoch = Arc::new(AtomicU64::new(0));
        let draining = Arc::new(AtomicBool::new(false));
        let underruns = Arc::new(AtomicUsize::new(0));
        let mut ctx = make_test_ctx(
            cons,
            Arc::clone(&flush_epoch),
            Arc::clone(&draining),
            Arc::clone(&underruns),
        );
        let mut resampler = StreamingMonoResampler::new(SRC_RATE, DST_RATE);

        let mut schedule = vec![(0usize, 160usize)];
        for step in 0..10 {
            schedule.push((160 + step * 20, 20));
        }

        let mut src_cursor = 0usize;
        let mut pushed_samples = 0usize;
        let mut next_pkt_idx = 0usize;
        let mut output = Vec::new();
        let mut quiet_after_drain = 0usize;

        for cb_idx in 0..200 {
            let now_ms = cb_idx * 10;
            while next_pkt_idx < schedule.len() && schedule[next_pkt_idx].0 <= now_ms {
                let (_, dur_ms) = schedule[next_pkt_idx];
                let count = (SRC_RATE as usize * dur_ms) / 1000;
                let pcm: Vec<i16> = (0..count)
                    .map(|i| {
                        let phase =
                            2.0 * std::f64::consts::PI * SINE_HZ * ((src_cursor + i) as f64)
                                / f64::from(SRC_RATE);
                        (phase.sin() * SINE_PEAK).round() as i16
                    })
                    .collect();
                src_cursor += count;
                for s in resampler.push(&pcm16_to_f32(&pcm)) {
                    pushed_samples += 1;
                    assert!(prod.try_push(s).is_ok());
                }
                next_pkt_idx += 1;
                if next_pkt_idx == schedule.len() {
                    for s in resampler.flush() {
                        pushed_samples += 1;
                        assert!(prod.try_push(s).is_ok());
                    }
                    draining.store(true, Ordering::Release);
                }
            }

            let mono = if non_interleaved {
                invoke_non_interleaved_stereo_io_proc(&mut ctx, CALLBACK_FRAMES)
            } else {
                invoke_interleaved_stereo_io_proc(&mut ctx, CALLBACK_FRAMES)
            };
            let cb_peak = mono.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
            output.extend_from_slice(&mono);

            if draining.load(Ordering::Acquire)
                && ctx.cons.occupied_len() == 0
                && cb_peak < NEAR_ZERO_EPS
            {
                quiet_after_drain += 1;
                if quiet_after_drain >= 4 {
                    break;
                }
            } else {
                quiet_after_drain = 0;
            }
        }

        let first_active = output
            .iter()
            .position(|s| s.abs() > ACTIVE_EPS)
            .unwrap_or(0);
        let last_active = output
            .iter()
            .rposition(|s| s.abs() > ACTIVE_EPS)
            .unwrap_or(0);
        let active_span = last_active.saturating_sub(first_active) + 1;
        let duration_excess = active_span.saturating_sub(pushed_samples);
        let mut max_near_zero = 0usize;
        let mut run = 0usize;
        for &s in &output[first_active..=last_active] {
            if s.abs() < NEAR_ZERO_EPS {
                run += 1;
                max_near_zero = max_near_zero.max(run);
            } else {
                run = 0;
            }
        }
        let max_step = output
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        let underrun_count = underruns.load(Ordering::Relaxed);
        let fade_budget = fade_samples_for_rate(DST_RATE);

        println!(
            "[{layout_name}] pushed={pushed_samples} active_span={active_span} excess={duration_excess} max_near_zero={max_near_zero} ({:.2}ms) max_step={max_step:.6} underruns={underrun_count}",
            max_near_zero as f64 * 1000.0 / f64::from(DST_RATE)
        );

        assert_eq!(ctx.cons.occupied_len(), 0);
        assert!(underrun_count <= 1);
        assert!(
            max_near_zero < fade_budget,
            "{layout_name}: internal silence must stay < 3 ms ({fade_budget} frames), got {max_near_zero}"
        );
        assert!(
            duration_excess <= CALLBACK_FRAMES,
            "{layout_name}: duration excess must be <= {CALLBACK_FRAMES}, got {duration_excess}"
        );
        assert!(
            max_step < 0.05,
            "{layout_name}: peak adjacent step must stay < 0.05, got {max_step:.6}"
        );
    }

    /// [TC-AUD-055] [HAL IOProc Paced Playback Both Layouts]
    #[test]
    fn stream_writer_io_proc_eliminates_paced_stutter_across_both_buffer_layouts() {
        run_paced_io_proc(false);
        run_paced_io_proc(true);
    }

    /// [TC-AUD-056] [HAL IOProc Flush Epoch Cutoff]
    #[test]
    fn stream_writer_io_proc_flush_epoch_cutoff_clears_state_without_replay() {
        let rb = HeapRb::<f32>::new(16_384);
        let (mut prod, cons) = rb.split();
        let flush_epoch = Arc::new(AtomicU64::new(0));
        let draining = Arc::new(AtomicBool::new(false));
        let underruns = Arc::new(AtomicUsize::new(0));
        let mut ctx = make_test_ctx(
            cons,
            Arc::clone(&flush_epoch),
            Arc::clone(&draining),
            Arc::clone(&underruns),
        );

        // Trigger a single-frame mid-callback underrun on high-amplitude audio.
        for _ in 0..(CALLBACK_FRAMES * 13 - 1) {
            assert!(prod.try_push(0.85).is_ok());
        }
        for _ in 0..13 {
            let _ = invoke_interleaved_stereo_io_proc(&mut ctx, CALLBACK_FRAMES);
        }
        assert_eq!(underruns.load(Ordering::Relaxed), 1);

        // Bump flush_epoch (barge-in cutoff) and verify immediate silence without replaying old fade.
        flush_epoch.fetch_add(1, Ordering::AcqRel);
        let after_flush = invoke_non_interleaved_stereo_io_proc(&mut ctx, CALLBACK_FRAMES);
        assert!(
            after_flush.iter().all(|&s| s == 0.0),
            "flush_epoch cutoff must emit pure silence without old-turn fade residue"
        );

        // Partial new turn (< 120 ms) must not fast-resume after flush_epoch cutoff.
        for _ in 0..960 {
            assert!(prod.try_push(-0.4).is_ok());
        }
        let partial = invoke_interleaved_stereo_io_proc(&mut ctx, CALLBACK_FRAMES);
        assert!(
            partial.iter().all(|&s| s == 0.0),
            "post-cutoff turn must wait for full 120 ms onset prime"
        );
    }
}
