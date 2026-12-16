//! Device observations cross threads. Streams stay on the session thread.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use ringbuf::HeapCons;
use serde::{Deserialize, Serialize};
use sonlo_audio::capture::{AecConfig, CaptureTelemetry, PhysicalMicCapture};
use sonlo_audio::devices::{enumerate_cpal_input_devices, AudioDeviceInfo, QualifiedDevices};
use sonlo_audio::playback::{PlaybackTag, PushOutcome};
use sonlo_audio::virtual_mic::{
    inspect_virtual_mic_driver, StreamingPipelineStats, StreamingVirtualMicPipeline,
};
use sonlo_core::types::DeviceManifest;
use tokio::sync::mpsc;

use crate::RuntimeError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceReason {
    InputLost,
    DefaultChanged,
    Loopback,
    WriterLost,
    Restored,
}

pub struct DeviceSnapshot {
    pub inputs: Vec<AudioDeviceInfo>,
    pub writer_id: Option<u32>,
}

pub trait Capture {
    fn set_capture_active(&self, active: bool);
    fn telemetry(&self) -> &CaptureTelemetry;
    fn failed(&self) -> bool;
    fn report(&self, config: AecConfig) -> serde_json::Value;
}

pub trait Output {
    fn register_playback_turn(&self, _: u64) -> Option<PlaybackTag> {
        None
    }
    fn push_turn_pcm24k_observed(
        &self,
        _: PlaybackTag,
        _: &[i16],
        _: Option<&OnceLock<Instant>>,
    ) -> PushOutcome {
        PushOutcome::Stale
    }
    fn finish_tagged_turn_observed(
        &self,
        _: PlaybackTag,
        _: u32,
        _: Option<&OnceLock<Instant>>,
    ) -> PushOutcome {
        PushOutcome::Stale
    }
    fn cancel_tagged_turn(&self, _: PlaybackTag) {}
    fn monitors_speakers(&self) -> bool {
        false
    }
    fn push_raw(&self, samples: &[f32], rate: u32) -> bool {
        self.push_f32_mono(samples, rate);
        samples.iter().any(|&sample| sample != 0.0)
    }
    fn push_pcm24k_observed(&self, samples: &[i16], _: Option<&OnceLock<Instant>>) {
        self.push_pcm24k_mono(samples);
    }
    fn finish_turn_observed(&self, pause_ms: u32, _: Option<&OnceLock<Instant>>) {
        self.finish_turn_boundary(pause_ms);
    }
    fn writer_id(&self) -> Option<u32>;
    fn failed(&self) -> bool;
    fn route(&self) -> &str;
    fn push_pcm24k_mono(&self, samples: &[i16]);
    fn push_f32_mono(&self, samples: &[f32], rate: u32);
    fn finish_turn_boundary(&self, pause_ms: u32);
    fn mark_turn_draining(&self);
    fn flush_barge_in(&self);
    fn is_drained(&self) -> bool;
    fn wait_for_drain(&self, max_wait: Duration);
    fn stats(&self) -> StreamingPipelineStats;
}

pub trait DeviceSource {
    const SYSTEM_CAPTURE: bool = false;
    type Input: Capture;
    type Playback: Output;

    fn observations(&mut self) -> &mut mpsc::Receiver<DeviceSnapshot>;
    fn open_input(
        &self,
        input: &AudioDeviceInfo,
        follow_default: bool,
        config: AecConfig,
    ) -> Result<(Self::Input, HeapCons<f32>), RuntimeError>;
    fn open_output(
        &self,
        monitor: bool,
        sink_only: bool,
        required_writer: Option<u32>,
    ) -> Result<Self::Playback, RuntimeError>;
}

pub(crate) enum InputBinding {
    Fixed(String),
    Default,
    Scripted,
}

impl InputBinding {
    pub(crate) fn resolve<'a>(
        &self,
        inputs: &'a QualifiedDevices,
    ) -> Result<Option<&'a AudioDeviceInfo>, DeviceReason> {
        if matches!(self, Self::Scripted) {
            return Ok(None);
        }
        if inputs.default_input_error.is_some() {
            return Err(DeviceReason::Loopback);
        }
        inputs
            .physical_mics
            .iter()
            .find(|mic| match self {
                Self::Fixed(uid) => mic.uid == *uid,
                Self::Default => mic.is_default_input,
                Self::Scripted => false,
            })
            .map(Some)
            .ok_or(DeviceReason::InputLost)
    }
}

pub(crate) struct SystemDevices {
    manifest: DeviceManifest,
    rx: mpsc::Receiver<DeviceSnapshot>,
    observer: tokio::task::JoinHandle<()>,
}

impl SystemDevices {
    pub(crate) fn new(manifest: DeviceManifest) -> Self {
        let (tx, rx) = mpsc::channel(4);
        let source = manifest.clone();
        let observer = tokio::spawn(async move {
            loop {
                let manifest = source.clone();
                let Ok(snapshot) = tokio::task::spawn_blocking(move || {
                    let inputs = enumerate_cpal_input_devices();
                    let driver = inspect_virtual_mic_driver(&manifest);
                    DeviceSnapshot {
                        inputs,
                        writer_id: driver
                            .hidden_writer_device_id
                            .filter(|_| driver.tr24_isolation_passed),
                    }
                })
                .await
                else {
                    break;
                };
                if tx.send(snapshot).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        });
        Self {
            manifest,
            rx,
            observer,
        }
    }
}

impl Drop for SystemDevices {
    fn drop(&mut self) {
        self.observer.abort();
    }
}

impl DeviceSource for SystemDevices {
    const SYSTEM_CAPTURE: bool = true;
    type Input = PhysicalMicCapture;
    type Playback = StreamingVirtualMicPipeline;

    fn observations(&mut self) -> &mut mpsc::Receiver<DeviceSnapshot> {
        &mut self.rx
    }

    fn open_input(
        &self,
        input: &AudioDeviceInfo,
        follow_default: bool,
        config: AecConfig,
    ) -> Result<(Self::Input, HeapCons<f32>), RuntimeError> {
        Ok(PhysicalMicCapture::start_uid(
            &input.uid,
            follow_default,
            &self.manifest,
            config,
        )?)
    }

    fn open_output(
        &self,
        monitor: bool,
        sink_only: bool,
        required_writer: Option<u32>,
    ) -> Result<Self::Playback, RuntimeError> {
        Ok(StreamingVirtualMicPipeline::start_bound(
            &self.manifest,
            monitor,
            sink_only,
            required_writer,
        )?)
    }
}

impl Capture for PhysicalMicCapture {
    fn set_capture_active(&self, active: bool) {
        self.set_capture_active(active);
    }
    fn telemetry(&self) -> &CaptureTelemetry {
        self.telemetry()
    }
    fn failed(&self) -> bool {
        self.stats().render_errors != 0
    }
    fn report(&self, config: AecConfig) -> serde_json::Value {
        crate::capture_aec_report(Some(self), config)
    }
}

impl Output for StreamingVirtualMicPipeline {
    fn register_playback_turn(&self, id: u64) -> Option<PlaybackTag> {
        Some(self.register_playback_turn(id))
    }
    fn push_turn_pcm24k_observed(
        &self,
        tag: PlaybackTag,
        pcm: &[i16],
        first: Option<&OnceLock<Instant>>,
    ) -> PushOutcome {
        self.push_turn_pcm24k_observed(tag, pcm, first)
    }
    fn finish_tagged_turn_observed(
        &self,
        tag: PlaybackTag,
        pause: u32,
        first: Option<&OnceLock<Instant>>,
    ) -> PushOutcome {
        self.finish_tagged_turn_observed(tag, pause, first)
    }
    fn cancel_tagged_turn(&self, tag: PlaybackTag) {
        self.cancel_tagged_turn(tag);
    }
    fn monitors_speakers(&self) -> bool {
        self.monitors_speakers()
    }
    fn push_raw(&self, samples: &[f32], rate: u32) -> bool {
        self.push_f32_mono(samples, rate)
    }
    fn push_pcm24k_observed(&self, samples: &[i16], first: Option<&OnceLock<Instant>>) {
        self.push_pcm24k_observed(samples, first);
    }
    fn finish_turn_observed(&self, pause_ms: u32, first: Option<&OnceLock<Instant>>) {
        self.finish_turn_observed(pause_ms, first);
    }
    fn writer_id(&self) -> Option<u32> {
        self.writer_id()
    }
    fn failed(&self) -> bool {
        self.stream_failed()
    }
    fn route(&self) -> &str {
        self.route()
    }
    fn push_pcm24k_mono(&self, samples: &[i16]) {
        self.push_pcm24k_mono(samples);
    }
    fn push_f32_mono(&self, samples: &[f32], rate: u32) {
        self.push_f32_mono(samples, rate);
    }
    fn finish_turn_boundary(&self, pause_ms: u32) {
        self.finish_turn_boundary(pause_ms);
    }
    fn mark_turn_draining(&self) {
        self.mark_turn_draining();
    }
    fn flush_barge_in(&self) {
        self.flush_barge_in();
    }
    fn is_drained(&self) -> bool {
        self.is_drained()
    }
    fn wait_for_drain(&self, max_wait: Duration) {
        self.wait_for_drain(max_wait);
    }
    fn stats(&self) -> StreamingPipelineStats {
        self.stats()
    }
}
