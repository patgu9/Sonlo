//! macOS `VoiceProcessingIO` `AudioUnit` capture backend with hardware AEC, AGC, and ducking.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use coreaudio_sys::{
    kAUVoiceIOOtherAudioDuckingLevelDefault, kAUVoiceIOOtherAudioDuckingLevelMax,
    kAUVoiceIOOtherAudioDuckingLevelMid, kAUVoiceIOOtherAudioDuckingLevelMin,
    kAUVoiceIOProperty_BypassVoiceProcessing, kAUVoiceIOProperty_MuteOutput,
    kAUVoiceIOProperty_OtherAudioDuckingConfiguration, kAUVoiceIOProperty_VoiceProcessingEnableAGC,
    kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
    kAudioOutputUnitProperty_CurrentDevice, kAudioOutputUnitProperty_EnableIO,
    kAudioOutputUnitProperty_SetInputCallback, kAudioUnitManufacturer_Apple,
    kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitProperty_SetRenderCallback,
    kAudioUnitProperty_StreamFormat, kAudioUnitRenderAction_OutputIsSilence,
    kAudioUnitScope_Global, kAudioUnitScope_Input, kAudioUnitScope_Output,
    kAudioUnitSubType_VoiceProcessingIO, kAudioUnitType_Output, AURenderCallbackStruct,
    AUVoiceIOOtherAudioDuckingConfiguration, AudioBuffer, AudioBufferList,
    AudioComponentDescription, AudioComponentFindNext, AudioComponentInstanceDispose,
    AudioComponentInstanceNew, AudioOutputUnitStart, AudioOutputUnitStop,
    AudioStreamBasicDescription, AudioTimeStamp, AudioUnit, AudioUnitGetProperty,
    AudioUnitInitialize, AudioUnitRender, AudioUnitRenderActionFlags, AudioUnitSetProperty,
    AudioUnitUninitialize, OSStatus,
};
use ringbuf::traits::{Producer, Split};
use ringbuf::HeapCons;
use sonlo_core::types::SonloError;

use super::hal_devices::{get_device_nominal_sample_rate, translate_uid_to_audio_device_id};
use crate::capture::{
    capture_ring, AecConfig, AecDuckingLevel, CaptureBackend, CaptureState, StartedCapture,
};
use crate::devices::AudioDeviceInfo;

const OUTPUT_BUS: u32 = 0;
const INPUT_BUS: u32 = 1;
const MIN_SCRATCH_FRAMES: u32 = 16_384;
const BYTES_PER_FRAME: u32 = std::mem::size_of::<f32>() as u32;

struct VpioCallbackCtx {
    unit: AudioUnit,
    state: Arc<CaptureState>,
    producer: ringbuf::HeapProd<f32>,
    scratch: Vec<f32>,
}

pub(crate) struct VoiceProcessingIo {
    unit: AudioUnit,
    ctx_ptr: *mut VpioCallbackCtx,
}

impl VoiceProcessingIo {
    pub(crate) fn new() -> Result<Self, SonloError> {
        let description = AudioComponentDescription {
            componentType: kAudioUnitType_Output,
            componentSubType: kAudioUnitSubType_VoiceProcessingIO,
            componentManufacturer: kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        // SAFETY: The component description is initialized and borrowed only for the call.
        let component =
            unsafe { AudioComponentFindNext(ptr::null_mut(), ptr::from_ref(&description)) };
        if component.is_null() {
            return Err(SonloError::Audio(
                "macOS VoiceProcessingIO component is unavailable".into(),
            ));
        }
        let mut unit = ptr::null_mut();
        // SAFETY: The component came from AudioComponentFindNext and the output pointer is valid.
        let status = unsafe { AudioComponentInstanceNew(component, ptr::from_mut(&mut unit)) };
        if unit.is_null() {
            check_status("create instance", status)?;
            return Err(SonloError::Audio(
                "VoiceProcessingIO returned a null instance".into(),
            ));
        }
        let owned = Self {
            unit,
            ctx_ptr: ptr::null_mut(),
        };
        check_status("create instance", status)?;
        Ok(owned)
    }

    pub(crate) fn start(
        selected: &AudioDeviceInfo,
        aec: AecConfig,
    ) -> Result<(StartedCapture, HeapCons<f32>), SonloError> {
        let device_id = translate_uid_to_audio_device_id(&selected.uid).ok_or_else(|| {
            SonloError::Audio(format!(
                "cannot resolve CoreAudio input UID {:?}",
                selected.uid
            ))
        })?;
        let sample_rate = get_device_nominal_sample_rate(device_id).unwrap_or(48_000);
        let mut capture = Self::new()?;

        // VoiceProcessingIO needs both buses for its echo reference. Only the input bus
        // is bound to the qualified microphone. The output follows the system default.
        capture.set_property(
            kAudioOutputUnitProperty_EnableIO,
            kAudioUnitScope_Input,
            INPUT_BUS,
            &1u32,
            "enable input bus",
        )?;
        capture.set_property(
            kAudioOutputUnitProperty_EnableIO,
            kAudioUnitScope_Output,
            OUTPUT_BUS,
            &1u32,
            "enable output bus",
        )?;
        capture.set_property(
            kAudioOutputUnitProperty_CurrentDevice,
            kAudioUnitScope_Input,
            INPUT_BUS,
            &device_id,
            "bind physical microphone",
        )?;

        let format = AudioStreamBasicDescription {
            mSampleRate: f64::from(sample_rate),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: BYTES_PER_FRAME,
            mFramesPerPacket: 1,
            mBytesPerFrame: BYTES_PER_FRAME,
            mChannelsPerFrame: 1,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        capture.set_property(
            kAudioUnitProperty_StreamFormat,
            kAudioUnitScope_Output,
            INPUT_BUS,
            &format,
            "set input capture format",
        )?;
        capture.set_property(
            kAudioUnitProperty_StreamFormat,
            kAudioUnitScope_Input,
            OUTPUT_BUS,
            &format,
            "set output render format",
        )?;

        let ducking_configured = capture.configure_voice_processing(aec)?;

        let max_frames = capture.maximum_frames_per_slice()?.max(MIN_SCRATCH_FRAMES);
        let state = Arc::new(CaptureState::default());
        let (producer, consumer) = capture_ring(sample_rate).split();
        capture.ctx_ptr = Box::into_raw(Box::new(VpioCallbackCtx {
            unit: capture.unit,
            state: Arc::clone(&state),
            producer,
            scratch: vec![0.0; max_frames as usize],
        }));
        let input_callback = AURenderCallbackStruct {
            inputProc: Some(vpio_input_callback),
            inputProcRefCon: capture.ctx_ptr.cast(),
        };
        capture.set_global(
            kAudioOutputUnitProperty_SetInputCallback,
            &input_callback,
            "register input callback",
        )?;
        let output_callback = AURenderCallbackStruct {
            inputProc: Some(vpio_silent_render_callback),
            inputProcRefCon: ptr::null_mut(),
        };
        capture.set_property(
            kAudioUnitProperty_SetRenderCallback,
            kAudioUnitScope_Input,
            OUTPUT_BUS,
            &output_callback,
            "register silent render callback",
        )?;

        // SAFETY: The live instance has its formats and callbacks configured, and the input
        // callback context has a stable heap address owned by capture until teardown.
        let status = unsafe { AudioUnitInitialize(capture.unit) };
        check_status("initialize", status)?;
        // SAFETY: Initialization succeeded and the callback context remains valid.
        let status = unsafe { AudioOutputUnitStart(capture.unit) };
        check_status("start", status)?;

        Ok((
            StartedCapture {
                backend: CaptureBackend::VoiceProcessingIo { _unit: capture },
                state,
                sample_rate,
                ducking_configured,
            },
            consumer,
        ))
    }

    fn set_property<T>(
        &self,
        property: u32,
        scope: u32,
        bus: u32,
        value: &T,
        operation: &str,
    ) -> Result<(), SonloError> {
        // SAFETY: The instance is live. Each caller supplies the CoreAudio value type for
        // the property, scope, and bus, and AudioUnitSetProperty copies the bytes.
        let status = unsafe {
            AudioUnitSetProperty(
                self.unit,
                property,
                scope,
                bus,
                ptr::from_ref(value).cast(),
                std::mem::size_of::<T>() as u32,
            )
        };
        check_status(operation, status)
    }

    fn set_global<T>(&self, property: u32, value: &T, operation: &str) -> Result<(), SonloError> {
        self.set_property(
            property,
            kAudioUnitScope_Global,
            OUTPUT_BUS,
            value,
            operation,
        )
    }

    pub(crate) fn configure_voice_processing(&self, aec: AecConfig) -> Result<bool, SonloError> {
        self.set_global(
            kAUVoiceIOProperty_BypassVoiceProcessing,
            &0u32,
            "enable voice processing",
        )?;
        self.set_global(
            kAUVoiceIOProperty_VoiceProcessingEnableAGC,
            &u32::from(aec.agc_enabled),
            "configure AGC",
        )?;
        let ducking_configured = self.configure_ducking(aec);
        // Keep VPIO uplink unmuted across startup and idle states: setting MuteOutput = 1 makes
        // macOS engage process-wide kAudioHardwarePropertyProcessInputMute, silencing in-process
        // virtual mic readback. Idle gating is enforced lock-free via CaptureState::active.
        self.set_global(
            kAUVoiceIOProperty_MuteOutput,
            &0u32,
            "keep voice processing uplink unmuted",
        )?;
        Ok(ducking_configured)
    }

    fn configure_ducking(&self, aec: AecConfig) -> bool {
        let config = AUVoiceIOOtherAudioDuckingConfiguration {
            mEnableAdvancedDucking: u8::from(aec.advanced_ducking),
            mDuckingLevel: match aec.ducking_level {
                AecDuckingLevel::Default => kAUVoiceIOOtherAudioDuckingLevelDefault,
                AecDuckingLevel::Min => kAUVoiceIOOtherAudioDuckingLevelMin,
                AecDuckingLevel::Mid => kAUVoiceIOOtherAudioDuckingLevelMid,
                AecDuckingLevel::Max => kAUVoiceIOOtherAudioDuckingLevelMax,
            },
        };
        if let Err(error) = self.set_global(
            kAUVoiceIOProperty_OtherAudioDuckingConfiguration,
            &config,
            "configure other audio ducking",
        ) {
            tracing::warn!(%error, "VoiceProcessingIO other audio ducking is unavailable");
            return false;
        }
        true
    }

    fn maximum_frames_per_slice(&self) -> Result<u32, SonloError> {
        let mut frames = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: The unit is live, and frames and size point to writable UInt32 storage.
        let status = unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAudioUnitProperty_MaximumFramesPerSlice,
                kAudioUnitScope_Global,
                OUTPUT_BUS,
                ptr::from_mut(&mut frames).cast(),
                ptr::from_mut(&mut size),
            )
        };
        check_status("query maximum frames per slice", status)?;
        Ok(frames)
    }

    #[cfg(test)]
    pub(crate) fn mute_output_property(&self) -> Result<u32, SonloError> {
        let mut muted = u32::MAX;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: The unit is live, and muted and size point to writable UInt32 storage.
        let status = unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAUVoiceIOProperty_MuteOutput,
                kAudioUnitScope_Global,
                OUTPUT_BUS,
                ptr::from_mut(&mut muted).cast(),
                ptr::from_mut(&mut size),
            )
        };
        check_status("query voice processing mute output", status)?;
        Ok(muted)
    }
}

impl Drop for VoiceProcessingIo {
    fn drop(&mut self) {
        // SAFETY: We own the live instance and preserve the supplied callback context through
        // stop, uninitialize, and disposal, including when setup failed before start.
        let (stopped, uninitialized, disposed) = unsafe {
            (
                AudioOutputUnitStop(self.unit),
                AudioUnitUninitialize(self.unit),
                AudioComponentInstanceDispose(self.unit),
            )
        };
        if disposed != 0 {
            tracing::warn!(
                stopped,
                uninitialized,
                disposed,
                "VoiceProcessingIO disposal failed"
            );
        }
        if !self.ctx_ptr.is_null() && (stopped == 0 || uninitialized == 0 || disposed == 0) {
            // SAFETY: A successful stop, uninitialize, or disposal prevents further callbacks.
            // This is the sole owner of the pointer created with Box::into_raw.
            unsafe { drop(Box::from_raw(self.ctx_ptr)) };
        }
    }
}

fn check_status(operation: &str, status: OSStatus) -> Result<(), SonloError> {
    if status == 0 {
        Ok(())
    } else {
        Err(SonloError::Audio(format!(
            "VoiceProcessingIO could not {operation} (OSStatus {status})"
        )))
    }
}

fn capture_byte_size(frames: u32, scratch_frames: usize) -> Option<u32> {
    if frames as usize > scratch_frames {
        return None;
    }
    frames.checked_mul(BYTES_PER_FRAME)
}

fn publish_captured_frames(
    state: &CaptureState,
    producer: &mut ringbuf::HeapProd<f32>,
    samples: &[f32],
) {
    if state.active.load(Ordering::Acquire) {
        let pushed = producer.push_slice(samples);
        state.record_dropped_frames(samples.len() - pushed);
    }
}

unsafe extern "C" fn vpio_input_callback(
    ref_con: *mut c_void,
    io_action_flags: *mut AudioUnitRenderActionFlags,
    timestamp: *const AudioTimeStamp,
    _bus: u32,
    frames: u32,
    _io_data: *mut AudioBufferList,
) -> OSStatus {
    // SAFETY: This is the only callback that uses the context. CoreAudio serializes input
    // callbacks for this unit, and the owner never accesses the context until teardown.
    let ctx = unsafe { &mut *ref_con.cast::<VpioCallbackCtx>() };
    ctx.state.input_callbacks.fetch_add(1, Ordering::Relaxed);
    let Some(byte_size) = capture_byte_size(frames, ctx.scratch.len()) else {
        ctx.state.record_dropped_frames(frames as usize);
        return 0;
    };
    let scratch_data = ctx.scratch.as_mut_ptr().cast();
    let mut buffers = AudioBufferList {
        mNumberBuffers: 1,
        mBuffers: [AudioBuffer {
            mNumberChannels: 1,
            mDataByteSize: byte_size,
            mData: scratch_data,
        }],
    };
    // SAFETY: CoreAudio supplies the flags and timestamp for this render. The one-buffer
    // list refers to aligned scratch storage that can hold all requested mono f32 frames.
    let status = unsafe {
        AudioUnitRender(
            ctx.unit,
            io_action_flags,
            timestamp,
            INPUT_BUS,
            frames,
            ptr::from_mut(&mut buffers),
        )
    };
    if status != 0
        || buffers.mBuffers[0].mData != scratch_data
        || buffers.mBuffers[0].mDataByteSize != byte_size
    {
        ctx.state.render_errors.fetch_add(1, Ordering::Relaxed);
        return 0;
    }
    let count = frames as usize;
    publish_captured_frames(&ctx.state, &mut ctx.producer, &ctx.scratch[..count]);
    0
}

unsafe extern "C" fn vpio_silent_render_callback(
    _ref_con: *mut c_void,
    io_action_flags: *mut AudioUnitRenderActionFlags,
    _timestamp: *const AudioTimeStamp,
    _bus: u32,
    _frames: u32,
    io_data: *mut AudioBufferList,
) -> OSStatus {
    if !io_action_flags.is_null() {
        // SAFETY: CoreAudio supplies a writable flags word for the duration of this callback.
        unsafe { *io_action_flags |= kAudioUnitRenderAction_OutputIsSilence };
    }
    // SAFETY: CoreAudio supplies either a null pointer or a valid writable buffer list and
    // its writable audio buffers for this callback.
    unsafe { zero_output_buffers(io_data) };
    0
}

/// # Safety
/// A non-null list must describe valid buffer descriptors and writable non-null data
/// pointers for the declared sizes.
unsafe fn zero_output_buffers(io_data: *mut AudioBufferList) {
    if io_data.is_null() {
        return;
    }
    // SAFETY: The caller supplies a valid list. Field projection avoids forming a reference
    // to the AudioBufferList and its one-element representation of the flexible array.
    let (count, buffers) = unsafe {
        (
            ptr::addr_of!((*io_data).mNumberBuffers).read() as usize,
            ptr::addr_of_mut!((*io_data).mBuffers).cast::<AudioBuffer>(),
        )
    };
    for index in 0..count {
        // SAFETY: The list has count initialized descriptors. A raw read does not borrow the
        // list or the corresponding audio data.
        let buffer = unsafe { buffers.add(index).read() };
        if !buffer.mData.is_null() && buffer.mDataByteSize != 0 {
            // SAFETY: The caller provides a writable region of exactly this byte count.
            unsafe {
                buffer
                    .mData
                    .cast::<u8>()
                    .write_bytes(0, buffer.mDataByteSize as usize);
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use ringbuf::traits::Consumer;

    use super::*;

    /// [TC-AUD-037] VPIO accepts a full scratch buffer and drops larger frames.
    #[test]
    fn vpio_frame_bounds_allow_scratch_capacity_only() {
        assert_eq!(capture_byte_size(512, 16_384), Some(2_048));
        assert_eq!(capture_byte_size(4_096, 16_384), Some(16_384));
        assert_eq!(capture_byte_size(16_384, 16_384), Some(65_536));
        assert_eq!(capture_byte_size(16_385, 16_384), None);
        assert_eq!(capture_byte_size(u32::MAX, usize::MAX), None);
    }

    /// [TC-AUD-038] Render clears all valid buffers, including the flexible-array tail.
    #[test]
    fn vpio_silence_zeroes_multiple_valid_buffers() {
        #[repr(C)]
        struct BufferList {
            count: u32,
            buffers: [AudioBuffer; 3],
        }
        let mut first = [1u8; 4];
        let mut last = [2u8; 7];
        let mut buffer_list = BufferList {
            count: 3,
            buffers: [
                AudioBuffer {
                    mNumberChannels: 1,
                    mDataByteSize: 4,
                    mData: first.as_mut_ptr().cast(),
                },
                AudioBuffer {
                    mNumberChannels: 1,
                    mDataByteSize: 4,
                    mData: ptr::null_mut(),
                },
                AudioBuffer {
                    mNumberChannels: 1,
                    mDataByteSize: 5,
                    mData: last.as_mut_ptr().cast(),
                },
            ],
        };
        assert_eq!(
            std::mem::offset_of!(BufferList, buffers),
            std::mem::offset_of!(AudioBufferList, mBuffers),
        );
        // SAFETY: The list has a compatible C header and three descriptors. Each non-null
        // buffer is writable for at least the byte count in its descriptor.
        unsafe {
            zero_output_buffers(ptr::null_mut());
            zero_output_buffers(ptr::from_mut(&mut buffer_list).cast());
        }
        assert_eq!(first, [0; 4]);
        assert_eq!(last, [0, 0, 0, 0, 0, 2, 2]);
    }

    /// [TC-AUD-059] VPIO callback frame publisher enforces active gating and tracks ring drops.
    #[test]
    fn vpio_publish_captured_frames_gates_samples_and_records_overflow() {
        let state = CaptureState::default();
        let (mut producer, mut consumer) = ringbuf::HeapRb::<f32>::new(4).split();

        publish_captured_frames(&state, &mut producer, &[0.25, 0.5]);
        assert_eq!(consumer.try_pop(), None);
        assert_eq!(state.dropped_frames.load(Ordering::Relaxed), 0);

        state.active.store(true, Ordering::Release);
        publish_captured_frames(&state, &mut producer, &[0.125, 0.25, 0.5]);
        let mut received = Vec::new();
        while let Some(sample) = consumer.try_pop() {
            received.push(sample);
        }
        assert_eq!(received, vec![0.125, 0.25, 0.5]);
        assert_eq!(state.dropped_frames.load(Ordering::Relaxed), 0);

        state.active.store(false, Ordering::Release);
        publish_captured_frames(&state, &mut producer, &[0.75, -0.75]);
        assert_eq!(consumer.try_pop(), None);
        assert_eq!(state.dropped_frames.load(Ordering::Relaxed), 0);

        state.active.store(true, Ordering::Release);
        publish_captured_frames(&state, &mut producer, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(state.dropped_frames.load(Ordering::Relaxed), 2);
        let mut overflow_received = Vec::new();
        while let Some(sample) = consumer.try_pop() {
            overflow_received.push(sample);
        }
        assert_eq!(overflow_received, vec![1.0, 2.0, 3.0, 4.0]);
    }
}
