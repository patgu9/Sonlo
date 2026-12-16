//! Virtual microphone driver verification, loopback self-test,
//! test-mode speaker monitoring, and continuous streaming output pipeline.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::HeapRb;
use serde::{Deserialize, Serialize};

use sonlo_core::types::{DeviceManifest, SonloError};

pub use crate::playback::{pcm16_to_f32, resample_linear_mono, JitterPlaybackGate};

use crate::platform::{self, VirtualMicWriterBackend};
use crate::playback::{validate_sample_rate, CallbackUnderrunPuller};
use crate::resampler::StreamingMonoResampler;
use crate::{
    push_tagged_slice, PlaybackBlock, PlaybackCancelTable, PlaybackTag, PushOutcome,
    TaggedPlaybackConsumer, PLAYBACK_BLOCK_SAMPLES,
};

#[derive(Default)]
struct OutputResampler {
    owner: Option<PlaybackTag>,
    filter: Option<StreamingMonoResampler>,
    residual: usize,
    tail: Option<Vec<f32>>,
}
impl OutputResampler {
    fn reset(&mut self) {
        if let Some(filter) = &mut self.filter {
            filter.reset();
        }
        self.owner = None;
        self.residual = 0;
        self.tail = None;
    }
}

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
    let dev = cpal::default_host()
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

/// Streams 24 kHz translated PCM or 48 kHz passthrough PCM to the hidden virtual mic writer
/// with stateful resampling and a 120 ms jitter pre-buffer. Playback can drain or stop
/// immediately via `flush_barge_in`.
/// Optional speaker monitoring reads the visible microphone through lock-free SPSC rings.
/// A background thread resamples the monitor audio to keep locks and resampling out of callbacks.
pub struct StreamingVirtualMicPipeline {
    route: String,
    output_sample_rate: u32,
    out_prod: Option<Arc<Mutex<ringbuf::HeapProd<PlaybackBlock>>>>,
    out_resampler: Arc<Mutex<OutputResampler>>,
    table: Arc<PlaybackCancelTable>,
    turn_draining: Arc<AtomicBool>,
    output_underruns: Arc<AtomicUsize>,
    pushed_samples: Arc<AtomicUsize>,
    loopback_captured_samples: Arc<AtomicUsize>,
    loopback_peak_bits: Arc<std::sync::atomic::AtomicU32>,
    monitor_pending_samples: Arc<AtomicUsize>,
    monitor_pump_stop: Arc<AtomicBool>,
    monitor_pump_thread: Option<std::thread::JoinHandle<()>>,
    _mic_stream: Option<cpal::Stream>,
    monitor_stream: Option<cpal::Stream>,
    direct_speaker_stream: Option<cpal::Stream>,
    stream_error: Arc<AtomicBool>,
    hal_writer: Option<platform::LiveVirtualMicWriter>,
}

fn stream_error_callback(failed: &Arc<AtomicBool>) -> impl Fn(cpal::StreamError) + 'static {
    let failed = Arc::clone(failed);
    move |_| failed.store(true, Ordering::Release)
}

fn monitor_error_callback(
    monitor_pump_stop: &Arc<AtomicBool>,
) -> impl Fn(cpal::StreamError) + 'static {
    stream_error_callback(monitor_pump_stop)
}

impl Drop for StreamingVirtualMicPipeline {
    fn drop(&mut self) {
        self.monitor_pump_stop.store(true, Ordering::Release);
        if let Some(handle) = self.monitor_pump_thread.take() {
            let _ = handle.join();
        }
    }
}

fn push_translated(
    producer: &mut ringbuf::HeapProd<PlaybackBlock>,
    table: &PlaybackCancelTable,
    tag: PlaybackTag,
    samples: &[f32],
    first: Option<&OnceLock<Instant>>,
) -> PushOutcome {
    let (accepted, outcome) = push_tagged_slice(producer, table, tag, samples);
    if accepted > 0 {
        if let Some(slot) = first {
            slot.get_or_init(Instant::now);
        }
    }
    outcome
}

// Keep the pipeline on its owning thread because `cpal::Stream` can be `!Send`.
fn publish_monitor(
    publication: &Mutex<OutputResampler>,
    epoch: &PlaybackCancelTable,
    expected: u64,
    producer: &mut ringbuf::HeapProd<f32>,
    samples: &[f32],
) {
    let _guard = publication
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if epoch.epoch() == expected {
        producer.push_slice(samples);
    }
}

impl StreamingVirtualMicPipeline {
    pub fn start(
        manifest: &DeviceManifest,
        monitor_speakers: bool,
        force_sink_only: bool,
    ) -> Result<Self, SonloError> {
        Self::start_bound(manifest, monitor_speakers, force_sink_only, None)
    }

    pub fn writer_id(&self) -> Option<u32> {
        self.hal_writer
            .as_ref()
            .and_then(VirtualMicWriterBackend::device_id)
    }

    pub fn stream_failed(&self) -> bool {
        self.stream_error.load(Ordering::Acquire)
    }

    pub fn start_bound(
        manifest: &DeviceManifest,
        monitor_speakers: bool,
        force_sink_only: bool,
        required_writer: Option<u32>,
    ) -> Result<Self, SonloError> {
        let stream_error = Arc::new(AtomicBool::new(false));
        let out_resampler = Arc::new(Mutex::new(OutputResampler::default()));
        let table = Arc::new(PlaybackCancelTable::new());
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
                out_resampler,
                table,
                turn_draining,
                output_underruns,
                pushed_samples,
                loopback_captured_samples,
                loopback_peak_bits,
                monitor_pending_samples,
                monitor_pump_stop,
                monitor_pump_thread: None,
                _mic_stream: None,
                monitor_stream: None,
                direct_speaker_stream: None,
                stream_error,
                hal_writer: None,
            });
        }

        if let Some((hal_writer, driver_rate, prod)) = platform::LiveVirtualMicWriter::try_start(
            manifest,
            &table,
            &turn_draining,
            &output_underruns,
        )? {
            if required_writer.is_some() && required_writer != hal_writer.device_id() {
                return Err(SonloError::Audio("virtual writer changed".into()));
            }
            let visible_device_name = manifest.visible_device_name.as_str();
            let host = cpal::default_host();
            let mic_dev = host.input_devices().ok().and_then(|mut it| {
                it.find(|d| d.name().ok().as_deref() == Some(visible_device_name))
            });
            let monitor_spk = if mic_dev.is_some() && monitor_speakers {
                host.default_output_device()
            } else {
                None
            };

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

                if let Some(spk) = monitor_spk {
                    let spk_cfg = spk.default_output_config().map_err(|e| {
                        SonloError::Audio(format!("default_output_config failed: {e}"))
                    })?;
                    let spk_channels = (spk_cfg.channels() as usize).max(1);
                    let spk_rate =
                        validate_sample_rate(spk_cfg.sample_rate().0, "speaker monitor output")?;

                    let stage1 = HeapRb::<f32>::new((mic_rate as usize) * 8);
                    let (s1_prod, s1_cons) = stage1.split();
                    let stage2 = HeapRb::<f32>::new((spk_rate as usize) * 24);
                    let (s2_prod, mut s2_cons) = stage2.split();

                    let monitor_stopped = Arc::clone(&monitor_pump_stop);
                    let mflush_spk = Arc::clone(&table);
                    let mut seen_mflush_spk = mflush_spk.epoch();
                    let mut puller = CallbackUnderrunPuller::for_monitor(spk_rate);
                    let monitor_underruns = AtomicUsize::new(0);
                    let stream = spk
                        .build_output_stream(
                            &spk_cfg.into(),
                            move |buf: &mut [f32], _| {
                                if monitor_stopped.load(Ordering::Acquire) {
                                    buf.fill(0.0);
                                    return;
                                }
                                let cur_epoch = mflush_spk.epoch();
                                if cur_epoch != seen_mflush_spk {
                                    seen_mflush_spk = cur_epoch;
                                    while s2_cons.try_pop().is_some() {}
                                    puller.reset();
                                }
                                let total_frames = buf.len().div_ceil(spk_channels);
                                puller.begin(
                                    s2_cons.occupied_len(),
                                    false,
                                    total_frames,
                                    &monitor_underruns,
                                );
                                for frame in buf.chunks_mut(spk_channels) {
                                    let s = puller.next_sample(&mut s2_cons, &monitor_underruns);
                                    for ch in frame.iter_mut() {
                                        *ch = s;
                                    }
                                }
                            },
                            monitor_error_callback(&monitor_pump_stop),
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

                let pump_stopped = Arc::clone(&monitor_pump_stop);
                let cap_count = Arc::clone(&loopback_captured_samples);
                let peak_bits = Arc::clone(&loopback_peak_bits);
                let s = mdev
                    .build_input_stream(
                        &mcfg.into(),
                        move |data: &[f32], _| {
                            let mut monitor = mic_to_pump_prod
                                .as_mut()
                                .filter(|_| !pump_stopped.load(Ordering::Acquire));
                            let mut frames = 0usize;
                            let mut local_peak = 0.0_f32;
                            if mic_channels <= 1 {
                                frames = data.len();
                                for &x in data {
                                    let a = x.abs();
                                    if a > local_peak {
                                        local_peak = a;
                                    }
                                    if let Some(ref mut p) = monitor {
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
                                    if let Some(ref mut p) = monitor {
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
                        stream_error_callback(&stream_error),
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
                    let stop_flag = Arc::clone(&monitor_pump_stop);
                    let publication = Arc::clone(&out_resampler);
                    let flush_pump = Arc::clone(&table);
                    let pending_counter = Arc::clone(&monitor_pending_samples);
                    let handle = std::thread::Builder::new()
                        .name("sonlo-spk-monitor-pump".into())
                        .spawn(move || {
                            let mut rs = StreamingMonoResampler::new(mic_rate, spk_rate);
                            let mut seen_epoch = flush_pump.epoch();
                            let mut scratch = Vec::<f32>::with_capacity(2048);
                            let steady_cushion =
                                CallbackUnderrunPuller::monitor_prime_samples(spk_rate)
                                    + ((spk_rate as usize) * 30) / 1000;
                            while !stop_flag.load(Ordering::Acquire) {
                                let cur_epoch = flush_pump.epoch();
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
                                    std::thread::sleep(Duration::from_millis(2));
                                } else {
                                    let epoch_before = seen_epoch;
                                    let out = rs.push(&scratch);
                                    publish_monitor(
                                        &publication,
                                        &flush_pump,
                                        epoch_before,
                                        &mut s2_prod,
                                        &out,
                                    );
                                }
                                pending_counter.store(
                                    (s1_cons.occupied_len() + s2_prod.occupied_len())
                                        .saturating_sub(steady_cushion),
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
                out_resampler,
                table,
                turn_draining,
                output_underruns,
                pushed_samples,
                loopback_captured_samples,
                loopback_peak_bits,
                monitor_pending_samples,
                monitor_pump_stop,
                monitor_pump_thread,
                _mic_stream: mic_stream,
                monitor_stream,
                direct_speaker_stream: None,
                stream_error,
                hal_writer: Some(hal_writer),
            });
        }

        if required_writer.is_some() {
            return Err(SonloError::Audio("virtual writer unavailable".into()));
        }
        if monitor_speakers {
            if let Some(spk) = cpal::default_host().default_output_device() {
                let spk_cfg = spk
                    .default_output_config()
                    .map_err(|e| SonloError::Audio(format!("default_output_config failed: {e}")))?;
                let spk_channels = (spk_cfg.channels() as usize).max(1);
                let spk_rate =
                    validate_sample_rate(spk_cfg.sample_rate().0, "direct speaker output")?;
                let (prod, cons) = crate::playback::output_ring(spk_rate);
                let mut cons = TaggedPlaybackConsumer::new(cons, Arc::clone(&table));
                let drain_cb = Arc::clone(&turn_draining);
                let underruns_cb = Arc::clone(&output_underruns);

                let mut puller = CallbackUnderrunPuller::new(spk_rate);
                let stream = spk
                    .build_output_stream(
                        &spk_cfg.into(),
                        move |buf: &mut [f32], _| {
                            let total_frames = buf.len().div_ceil(spk_channels);
                            let draining = drain_cb.load(Ordering::Acquire);
                            puller.begin_tagged(&mut cons, draining, total_frames, &underruns_cb);
                            for frame in buf.chunks_mut(spk_channels) {
                                let s = puller.next_sample(&mut cons, &underruns_cb);
                                for ch in frame.iter_mut() {
                                    *ch = s;
                                }
                            }
                        },
                        stream_error_callback(&stream_error),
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
                    out_resampler,
                    table,
                    turn_draining,
                    output_underruns,
                    pushed_samples,
                    loopback_captured_samples,
                    loopback_peak_bits,
                    monitor_pending_samples,
                    monitor_pump_stop,
                    monitor_pump_thread: None,
                    _mic_stream: None,
                    monitor_stream: None,
                    direct_speaker_stream: Some(stream),
                    stream_error,
                    hal_writer: None,
                });
            }
        }

        Ok(Self {
            route: "sink_only (no virtual mic or speaker)".into(),
            output_sample_rate: 48_000,
            out_prod: None,
            out_resampler,
            table,
            turn_draining,
            output_underruns,
            pushed_samples,
            loopback_captured_samples,
            loopback_peak_bits,
            monitor_pending_samples,
            monitor_pump_stop,
            monitor_pump_thread: None,
            _mic_stream: None,
            monitor_stream: None,
            direct_speaker_stream: None,
            stream_error,
            hal_writer: None,
        })
    }

    pub fn monitors_speakers(&self) -> bool {
        self.monitor_stream.is_some() || self.direct_speaker_stream.is_some()
    }

    pub fn route(&self) -> &str {
        &self.route
    }

    pub fn push_pcm24k_mono(&self, samples: &[i16]) {
        self.push_pcm24k_observed(samples, None);
    }

    pub fn push_pcm24k_observed(&self, samples: &[i16], first: Option<&OnceLock<Instant>>) {
        self.push_turn_pcm24k_observed(self.table.untagged_tag(), samples, first);
    }

    pub fn register_playback_turn(&self, turn_gen: u64) -> PlaybackTag {
        self.table.allocate_slot(turn_gen)
    }

    pub fn cancel_tagged_turn(&self, tag: PlaybackTag) {
        self.table.cancel_tag(tag);
        let mut state = self
            .out_resampler
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.owner == Some(tag) {
            state.reset();
        }
    }

    pub fn push_turn_pcm24k_observed(
        &self,
        tag: PlaybackTag,
        samples: &[i16],
        first: Option<&OnceLock<Instant>>,
    ) -> PushOutcome {
        self.push_samples(tag, &pcm16_to_f32(samples), 24_000, first)
            .0
    }

    /// Returns true only if the output accepted a nonzero sample.
    pub fn push_f32_mono(&self, samples: &[f32], src_rate: u32) -> bool {
        self.push_samples(self.table.untagged_tag(), samples, src_rate, None)
            .1
    }

    fn push_samples(
        &self,
        tag: PlaybackTag,
        samples: &[f32],
        src_rate: u32,
        first: Option<&OnceLock<Instant>>,
    ) -> (PushOutcome, bool) {
        let mut state = self
            .out_resampler
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.table.is_live(tag) {
            return (PushOutcome::Stale, false);
        }
        if samples.is_empty() {
            return (PushOutcome::Accepted, false);
        }
        let mut producer = self
            .out_prod
            .as_ref()
            .map(|p| p.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        let resampled;
        let output = if src_rate == self.output_sample_rate {
            samples
        } else {
            if let Some(owner) = state.owner.filter(|owner| *owner != tag) {
                if self.table.is_live(owner) {
                    return (PushOutcome::Full, false);
                }
                state.reset();
            }
            if state.tail.is_some() {
                return (PushOutcome::Full, false);
            }
            // Reserve complete 10 ms input frames before advancing the stateful 24 kHz filter.
            if src_rate == 24_000 {
                let input = state.residual + samples.len();
                let frames = input / 240;
                let bound = (frames * self.output_sample_rate as usize).div_ceil(100);
                if producer
                    .as_ref()
                    .is_some_and(|p| p.vacant_len() < bound.div_ceil(PLAYBACK_BLOCK_SAMPLES))
                {
                    return (PushOutcome::Full, false);
                }
                state.residual = input % 240;
            } else {
                state.residual = 0;
            }
            state.owner = Some(tag);
            let filter = state.filter.get_or_insert_with(|| {
                StreamingMonoResampler::new(src_rate, self.output_sample_rate)
            });
            if filter.src_rate() != src_rate {
                *filter = StreamingMonoResampler::new(src_rate, self.output_sample_rate);
            }
            resampled = filter.push(samples);
            &resampled
        };
        if output.is_empty() {
            return (PushOutcome::Accepted, false);
        }
        let outcome = producer.as_mut().map_or(PushOutcome::Accepted, |p| {
            push_translated(
                p,
                &self.table,
                tag,
                output,
                first.filter(|_| self.hal_writer.is_some()),
            )
        });
        if outcome != PushOutcome::Accepted {
            return (outcome, false);
        }
        self.turn_draining.store(false, Ordering::Release);
        self.pushed_samples
            .fetch_add(output.len(), Ordering::Relaxed);
        (outcome, output.iter().any(|s| *s != 0.0))
    }

    /// Signals that the current utterance has no more incoming chunks so even short (<120 ms)
    /// utterances and final tails release immediately through `JitterPlaybackGate`.
    pub fn mark_turn_draining(&self) {
        self.turn_draining.store(true, Ordering::Release);
    }

    /// Flushes the resampler tail and queues `pause_ms` of silence between turns.
    pub fn finish_turn_boundary(&self, pause_ms: u32) {
        self.finish_turn_observed(pause_ms, None);
    }

    pub fn finish_turn_observed(&self, pause_ms: u32, first: Option<&OnceLock<Instant>>) {
        self.finish_tagged_turn_observed(self.table.untagged_tag(), pause_ms, first);
    }

    pub fn finish_tagged_turn_observed(
        &self,
        tag: PlaybackTag,
        pause_ms: u32,
        first: Option<&OnceLock<Instant>>,
    ) -> PushOutcome {
        let mut state = self
            .out_resampler
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.table.is_live(tag) {
            return PushOutcome::Stale;
        }
        let owns = state.owner == Some(tag);
        let mut tail = if owns {
            state.tail.take().unwrap_or_else(|| {
                state
                    .filter
                    .as_mut()
                    .map(StreamingMonoResampler::flush)
                    .unwrap_or_default()
            })
        } else {
            Vec::new()
        };
        let audio_len = tail.len();
        let total = audio_len + self.output_sample_rate as usize * pause_ms as usize / 1000;
        if let Some(prod) = &self.out_prod {
            let mut p = prod
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if total.div_ceil(PLAYBACK_BLOCK_SAMPLES) > p.vacant_len() {
                if owns {
                    if tag.slot == 0 {
                        state.reset();
                    } else {
                        state.tail = Some(tail);
                    }
                }
                return PushOutcome::Full;
            }
            tail.resize(total, 0.);
            let result = push_translated(
                &mut p,
                &self.table,
                tag,
                &tail,
                first.filter(|_| audio_len > 0 && self.hal_writer.is_some()),
            );
            if result != PushOutcome::Accepted {
                return result;
            }
        }
        if owns {
            state.owner = None;
            state.residual = 0;
        }
        self.pushed_samples.fetch_add(total, Ordering::Relaxed);
        self.mark_turn_draining();
        PushOutcome::Accepted
    }

    pub fn flush_barge_in(&self) {
        let mut state = self
            .out_resampler
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.table.advance_epoch();
        state.reset();
        self.turn_draining.store(false, Ordering::Release);
    }

    /// Includes the unread part of the current callback block.
    pub fn pending_output_samples(&self) -> usize {
        let out_rem = self.table.pending_samples();
        let mon_rem = if self.monitor_pump_stop.load(Ordering::Acquire) {
            0
        } else {
            self.monitor_pending_samples.load(Ordering::Relaxed)
        };
        out_rem + mon_rem
    }

    /// Checks both queues for pending samples via `pending_output_samples`.
    pub fn is_drained(&self) -> bool {
        self.pending_output_samples() == 0
    }

    /// Waits up to `max_wait` for both queues to drain before the hardware playback margin.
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
mod offline_tests {
    use super::*;
    use crate::manifest::load_device_manifest;

    /// [TC-AUD-091]
    #[test]
    fn offline_monitor_batch_prepared_before_flush_never_reaches_speaker() {
        let pipeline =
            StreamingVirtualMicPipeline::start(&load_device_manifest().unwrap(), false, true)
                .unwrap();
        let (mut producer, mut speaker) = HeapRb::<f32>::new(8).split();
        let epoch = &pipeline.table;
        let before = epoch.epoch();
        pipeline.flush_barge_in();
        publish_monitor(
            &pipeline.out_resampler,
            epoch,
            before,
            &mut producer,
            &[0.8],
        );
        publish_monitor(
            &pipeline.out_resampler,
            epoch,
            epoch.epoch(),
            &mut producer,
            &[0.2],
        );
        assert_eq!(speaker.try_pop(), Some(0.2));
        assert_eq!(speaker.try_pop(), None);
    }

    /// [TC-AUD-090]
    #[test]
    fn offline_full_sink_counts_only_accepted_audio_and_discards_partial_blocks() {
        let mut pipeline =
            StreamingVirtualMicPipeline::start(&load_device_manifest().unwrap(), false, true)
                .unwrap();
        let (producer, raw) = HeapRb::new(1).split();
        let mut sink = TaggedPlaybackConsumer::new(raw, Arc::clone(&pipeline.table));
        pipeline.out_prod = Some(Arc::new(Mutex::new(producer)));
        pipeline.push_f32_mono(&[0.0, 0.0], 48_000);
        assert!(!pipeline.push_f32_mono(&[0.9], 48_000));
        assert_eq!(pipeline.stats().pushed_output_samples, 2);
        assert_eq!(sink.try_pop_live_sample(), Some(0.0));
        assert_eq!(sink.try_pop_live_sample(), Some(0.0));
        pipeline.push_f32_mono(&[0.8; 159], 16_000);
        pipeline.flush_barge_in();
        pipeline.push_f32_mono(&[0.0], 16_000);
        assert_eq!(sink.try_pop_live_sample(), None);
        assert!(pipeline.push_f32_mono(&[0.4], 48_000));
        assert_eq!(sink.try_pop_live_sample(), Some(0.4));
    }
}

#[cfg(test)]
mod device_events {
    use super::*;

    fn offline_pipeline() -> StreamingVirtualMicPipeline {
        let manifest = crate::manifest::load_device_manifest().expect("manifest");
        StreamingVirtualMicPipeline::start(&manifest, true, true).expect("offline sink")
    }

    /// [TC-AUD-066]
    #[test]
    fn device_events_monitor_loss_keeps_writer_healthy_and_ignores_monitor_backlog() {
        let pipeline = offline_pipeline();
        pipeline
            .monitor_pending_samples
            .store(800, Ordering::Release);
        assert!(!pipeline.is_drained());
        let monitor = monitor_error_callback(&pipeline.monitor_pump_stop);
        monitor(cpal::StreamError::DeviceNotAvailable);
        assert!(!pipeline.stream_failed());
        assert!(pipeline.is_drained());
        stream_error_callback(&pipeline.stream_error)(cpal::StreamError::DeviceNotAvailable);
        assert!(pipeline.stream_failed());
    }

    /// [TC-AUD-067]
    #[test]
    fn device_events_output_flush_excludes_partial_24k_block_from_48k_playback() {
        let mut pipeline = offline_pipeline();
        let (prod, raw) = HeapRb::new(8).split();
        let mut cons = TaggedPlaybackConsumer::new(raw, Arc::clone(&pipeline.table));
        pipeline.out_prod = Some(Arc::new(Mutex::new(prod)));
        pipeline.push_pcm24k_mono(&[16000; 239]);
        assert!(cons.try_pop_live_sample().is_none());
        pipeline.flush_barge_in();
        pipeline.push_pcm24k_mono(&[-16000; 480]);
        let samples: Vec<_> = std::iter::from_fn(|| cons.try_pop_live_sample()).collect();
        assert!(samples.len() > 800);
        assert!(samples.iter().any(|&s| s < -0.4));
        assert!(samples.iter().all(|&s| s < 0.1));
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;

    /// [TC-AUD-059]
    #[test]
    fn ptt_timing_full_ring_waits_for_first_accepted_sample() {
        let table = Arc::new(PlaybackCancelTable::new());
        let tag = table.untagged_tag();
        let (mut producer, raw) = HeapRb::new(1).split();
        let mut consumer = TaggedPlaybackConsumer::new(raw, Arc::clone(&table));
        assert_eq!(push_tagged_slice(&mut producer, &table, tag, &[0.0]).0, 1);
        let first = std::sync::OnceLock::new();
        push_translated(&mut producer, &table, tag, &[0.25], Some(&first));
        assert!(first.get().is_none());
        assert_eq!(consumer.try_pop_live_sample(), Some(0.0));
        push_translated(&mut producer, &table, tag, &[], Some(&first));
        assert!(first.get().is_none());
        push_translated(&mut producer, &table, tag, &[0.5], Some(&first));
        assert!(first.get().is_some());
        assert_eq!(consumer.try_pop_live_sample(), Some(0.5));
    }
}

/// [TC-AUD-107]
#[test]
fn tagged_sink_cancel_preserves_other_resampler_tail() {
    let pipeline = StreamingVirtualMicPipeline::start(
        &crate::manifest::load_device_manifest().expect("manifest"),
        false,
        true,
    )
    .expect("sink");
    let [a, b, c] = [0, 1, 2].map(|id| pipeline.register_playback_turn(id));
    let count = || pipeline.stats().pushed_output_samples;
    assert_eq!(
        pipeline.push_turn_pcm24k_observed(a, &[500; 239], None),
        PushOutcome::Accepted
    );
    assert_eq!(
        pipeline.finish_tagged_turn_observed(a, 0, None),
        PushOutcome::Accepted
    );
    let baseline = count();
    assert!(baseline > 0);
    assert_eq!(
        pipeline.push_turn_pcm24k_observed(b, &[700; 239], None),
        PushOutcome::Accepted
    );
    pipeline.cancel_tagged_turn(b);
    assert_eq!(
        pipeline.finish_tagged_turn_observed(b, 10, None),
        PushOutcome::Stale
    );
    assert_eq!(
        pipeline.push_turn_pcm24k_observed(c, &[500; 239], None),
        PushOutcome::Accepted
    );
    assert_eq!(count(), baseline);
    pipeline.cancel_tagged_turn(a);
    assert_eq!(
        pipeline.finish_tagged_turn_observed(c, 0, None),
        PushOutcome::Accepted
    );
    assert_eq!(count(), baseline * 2);
    pipeline.flush_barge_in();
    assert_eq!(
        pipeline.push_turn_pcm24k_observed(c, &[500; 240], None),
        PushOutcome::Stale
    );
}
