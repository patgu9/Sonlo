//! Virtual microphone driver verification (`P0-4` / `TR24`), loopback self-test,
//! test-mode speaker monitoring, and continuous streaming output pipeline.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use serde::{Deserialize, Serialize};

use sonlo_core::types::{DeviceManifest, SonloError};

pub use crate::playback::{pcm16_to_f32, resample_linear_mono, JitterPlaybackGate};

use crate::platform::{self, VirtualMicWriterBackend};
use crate::playback::{fade_samples_for_rate, validate_sample_rate, CallbackUnderrunPuller};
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

pub fn inspect_virtual_mic_driver(manifest: &DeviceManifest) -> VirtualMicDriverInspection {
    platform::inspect_virtual_mic(manifest)
}

pub fn run_virtual_mic_loopback(
    manifest: &DeviceManifest,
    input_mono: &[f32],
    input_sample_rate: u32,
    monitor_speakers: bool,
) -> Result<LoopbackVerificationReport, SonloError> {
    platform::run_virtual_mic_loopback(manifest, input_mono, input_sample_rate, monitor_speakers)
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
///   anti-aliased resampler pump thread (zero mutex locks / zero resampling in RT callbacks)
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
    _hal_writer: Option<platform::LiveVirtualMicWriter>,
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
                _hal_writer: None,
            });
        }

        if let Some((hal_writer, driver_rate, prod)) = platform::LiveVirtualMicWriter::try_start(
            manifest,
            &flush_epoch,
            &turn_draining,
            &output_underruns,
        )? {
            // Open visible read-only Sonlo Virtual Mic to verify live loopback and
            // optionally forward captured samples to default speakers in real time
            // via 100% lock-free SPSC rings + background anti-aliased resampler thread.
            let host = cpal::default_host();
            let mic_dev = host.input_devices().ok().and_then(|mut it| {
                it.find(|d| d.name().ok().as_deref() == Some(manifest.visible_device_name.as_str()))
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
                let mic_rate = validate_sample_rate(mcfg.sample_rate().0, "virtual mic input")?;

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
                                SonloError::Audio(format!("speaker monitor build failed: {e}"))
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
                    // real-time audio threads.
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
