//! Windows WASAPI/CPAL audio device enumeration and virtual microphone seam.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

use cpal::traits::{DeviceTrait, HostTrait};
use sonlo_core::types::{DeviceManifest, SonloError};

use crate::devices::{classify_output_route, AudioDeviceInfo, OutputDeviceInfo};
use crate::platform::VirtualMicWriterBackend;
use crate::virtual_mic::{LoopbackVerificationReport, VirtualMicDriverInspection};

type StaJob = Box<dyn FnOnce() + Send + 'static>;

static STA_TX: OnceLock<Mutex<mpsc::Sender<StaJob>>> = OnceLock::new();

fn sta_sender() -> &'static Mutex<mpsc::Sender<StaJob>> {
    STA_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<StaJob>();
        if let Err(err) = std::thread::Builder::new()
            .name("sonlo-wasapi-sta".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            })
        {
            tracing::warn!(error = %err, "failed to spawn WASAPI STA worker");
        }
        Mutex::new(tx)
    })
}

/// Runs a `cpal` WASAPI call on the process-wide persistent STA worker thread.
///
/// `cpal 0.15.3` caches its COM `IMMDeviceEnumerator` in a process-global `OnceLock`
/// initialized on whichever thread calls into WASAPI first, and tears down that thread's
/// STA apartment via `CoUninitialize()` on thread exit. Pinning WASAPI device queries to a
/// single never-exiting worker keeps the COM apartment valid for the process lifetime.
pub(crate) fn run_on_wasapi_sta<F, T>(job: F) -> Result<T, SonloError>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    let boxed: StaJob = Box::new(move || {
        let _ = reply_tx.send(job());
    });

    {
        let sender = sta_sender()
            .lock()
            .map_err(|_| SonloError::Audio("WASAPI STA worker mutex poisoned".into()))?;
        sender
            .send(boxed)
            .map_err(|_| SonloError::Audio("WASAPI STA worker unavailable".into()))?;
    }

    reply_rx
        .recv()
        .map_err(|_| SonloError::Audio("WASAPI STA worker failed to return job result".into()))
}

pub(crate) fn inspect_default_output_device() -> Option<OutputDeviceInfo> {
    run_on_wasapi_sta(|| {
        let name = cpal::default_host().default_output_device()?.name().ok()?;
        Some(OutputDeviceInfo {
            uid: name.clone(),
            route_kind: classify_output_route(&name, None, None, None),
            name,
            transport_type: None,
            data_source: None,
            jack_connected: None,
        })
    })
    .ok()
    .flatten()
}

pub(crate) fn enumerate_input_devices() -> Vec<AudioDeviceInfo> {
    run_on_wasapi_sta(|| {
        let host = cpal::default_host();
        let default_name = host.default_input_device().and_then(|d| d.name().ok());

        let Ok(devs) = host.input_devices() else {
            return Vec::new();
        };

        devs.filter_map(|d| {
            let name = d.name().ok()?;
            let is_default_input = default_name.as_deref() == Some(name.as_str());
            Some(AudioDeviceInfo {
                uid: name.clone(),
                name,
                is_default_input,
                is_aggregate: false,
                sub_device_uids: Vec::new(),
            })
        })
        .collect()
    })
    .unwrap_or_default()
}

pub(crate) fn inspect_virtual_mic(manifest: &DeviceManifest) -> VirtualMicDriverInspection {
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

pub(crate) fn run_virtual_mic_loopback(
    _manifest: &DeviceManifest,
    _input_mono: &[f32],
    _input_sample_rate: u32,
    _monitor_speakers: bool,
) -> Result<LoopbackVerificationReport, SonloError> {
    Err(SonloError::Audio(
        "Windows virtual mic driver loopback is not yet available".into(),
    ))
}

#[cfg(not(feature = "mock-manifest"))]
pub(crate) fn default_manifest_relative_paths() -> &'static [&'static str] {
    &[
        "drivers/windows-virtual-mic/generated/device-manifest.json",
        "drivers/macos-blackhole/generated/device-manifest.json",
    ]
}

pub(crate) struct LiveVirtualMicWriter;

impl VirtualMicWriterBackend for LiveVirtualMicWriter {
    fn try_start(
        _manifest: &DeviceManifest,
        _flush_epoch: &Arc<AtomicU64>,
        _draining: &Arc<AtomicBool>,
        _underruns: &Arc<AtomicUsize>,
    ) -> Result<Option<(Self, u32, ringbuf::HeapProd<f32>)>, SonloError> {
        Ok(None)
    }
}
