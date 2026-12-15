use std::ffi::c_void;
use std::ptr;

use core_foundation_sys::array::{CFArrayGetCount, CFArrayGetValueAtIndex, CFArrayRef};
use core_foundation_sys::base::{kCFAllocatorDefault, CFGetTypeID, CFRelease};
use core_foundation_sys::string::{
    __CFString, kCFStringEncodingUTF8, CFStringCreateWithBytes, CFStringGetCString,
    CFStringGetLength, CFStringGetMaximumSizeForEncoding, CFStringGetTypeID, CFStringRef,
};
use coreaudio_sys::{
    kAudioAggregateDevicePropertyActiveSubDeviceList,
    kAudioAggregateDevicePropertyFullSubDeviceList, kAudioDevicePropertyDataSource,
    kAudioDevicePropertyDeviceNameCFString, kAudioDevicePropertyDeviceUID,
    kAudioDevicePropertyJackIsConnected, kAudioDevicePropertyNominalSampleRate,
    kAudioDevicePropertyStreamConfiguration, kAudioDevicePropertyTransportType,
    kAudioDeviceTransportTypeAggregate, kAudioDeviceTransportTypeAutoAggregate,
    kAudioHardwarePropertyDefaultInputDevice, kAudioHardwarePropertyDefaultOutputDevice,
    kAudioHardwarePropertyDevices, kAudioHardwarePropertyTranslateUIDToDevice,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
    kAudioObjectUnknown, AudioBuffer, AudioBufferList, AudioDeviceID, AudioObjectGetPropertyData,
    AudioObjectGetPropertyDataSize, AudioObjectPropertyAddress,
};

use crate::devices::{classify_output_route, AudioDeviceInfo, OutputDeviceInfo};

fn cfstring_to_string(cf: CFStringRef) -> Option<String> {
    if cf.is_null() {
        return None;
    }
    // SAFETY: `cf` is verified non-null and points to a valid `CFString` for the call duration.
    unsafe {
        let len = CFStringGetLength(cf);
        let max_size = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
        if max_size <= 0 {
            return None;
        }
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

fn get_cfstring_property(device_id: AudioDeviceID, selector: u32) -> Option<String> {
    if device_id == kAudioObjectUnknown {
        return None;
    }
    let addr = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut cf_str: CFStringRef = ptr::null();
    let mut size = std::mem::size_of::<CFStringRef>() as u32;
    // SAFETY: `addr`, `size`, and `cf_str` are valid stack pointers matching the `CFStringRef`
    // property layout returned by CoreAudio for string selectors.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device_id,
            ptr::from_ref(&addr),
            0,
            ptr::null(),
            ptr::from_mut(&mut size),
            ptr::from_mut(&mut cf_str).cast::<c_void>(),
        )
    };
    if status != 0 || cf_str.is_null() {
        return None;
    }
    let result = cfstring_to_string(cf_str);
    // SAFETY: `cf_str` is a non-null CoreFoundation object retained for us by CoreAudio.
    unsafe { CFRelease(cf_str.cast::<c_void>()) };
    result
}

pub(crate) fn get_device_uid(device_id: AudioDeviceID) -> Option<String> {
    get_cfstring_property(device_id, kAudioDevicePropertyDeviceUID)
}

fn get_device_name(device_id: AudioDeviceID) -> Option<String> {
    get_cfstring_property(device_id, kAudioDevicePropertyDeviceNameCFString)
}

fn read_scalar_property<const N: usize>(
    object_id: u32,
    selector: u32,
    scope: u32,
) -> Option<[u8; N]> {
    // HAL scalar properties can require alignment up to that of Float64.
    #[repr(align(8))]
    struct ScalarBytes<const N: usize>([u8; N]);

    let addr = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut value = ScalarBytes([0; N]);
    let mut size = N as u32;
    // SAFETY: The aligned output buffer is writable for its declared byte count and
    // the property address and size pointers are valid for the duration of the call.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object_id,
            ptr::from_ref(&addr),
            0,
            ptr::null(),
            ptr::from_mut(&mut size),
            value.0.as_mut_ptr().cast::<c_void>(),
        )
    };
    (status == 0 && size as usize == N).then_some(value.0)
}

pub(super) fn is_alive(id: AudioDeviceID) -> bool {
    read_scalar_property(
        id,
        coreaudio_sys::kAudioDevicePropertyDeviceIsAlive,
        kAudioObjectPropertyScopeGlobal,
    )
    .is_some_and(|bytes| u32::from_ne_bytes(bytes) != 0)
}

fn get_default_device_id(selector: u32) -> Option<AudioDeviceID> {
    read_scalar_property(
        kAudioObjectSystemObject,
        selector,
        kAudioObjectPropertyScopeGlobal,
    )
    .map(u32::from_ne_bytes)
    .filter(|&id| id != kAudioObjectUnknown)
}

fn get_device_transport(device_id: AudioDeviceID) -> Option<u32> {
    read_scalar_property(
        device_id,
        kAudioDevicePropertyTransportType,
        kAudioObjectPropertyScopeGlobal,
    )
    .map(u32::from_ne_bytes)
}

pub(crate) fn get_device_nominal_sample_rate(device_id: AudioDeviceID) -> Option<u32> {
    let rate = f64::from_ne_bytes(read_scalar_property(
        device_id,
        kAudioDevicePropertyNominalSampleRate,
        kAudioObjectPropertyScopeGlobal,
    )?);
    ((8_000.0..=384_000.0).contains(&rate) && rate.fract() == 0.0).then_some(rate as u32)
}

pub(crate) fn translate_uid_to_audio_device_id(uid: &str) -> Option<AudioDeviceID> {
    let len = isize::try_from(uid.len()).ok()?;
    // SAFETY: The UID string provides `len` valid UTF-8 bytes for the duration of the call.
    let cf_uid = unsafe {
        CFStringCreateWithBytes(
            kCFAllocatorDefault,
            uid.as_ptr(),
            len,
            kCFStringEncodingUTF8,
            0,
        )
    };
    if cf_uid.is_null() {
        return None;
    }

    let addr = AudioObjectPropertyAddress {
        mSelector: kAudioHardwarePropertyTranslateUIDToDevice,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut device_id: AudioDeviceID = kAudioObjectUnknown;
    let mut size = std::mem::size_of::<AudioDeviceID>() as u32;
    // SAFETY: The qualifier points to a retained CFStringRef and the output points to a
    // writable AudioDeviceID. The function borrows both for the duration of the call.
    let status = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject,
            ptr::from_ref(&addr),
            std::mem::size_of::<CFStringRef>() as u32,
            ptr::from_ref(&cf_uid).cast::<c_void>(),
            ptr::from_mut(&mut size),
            ptr::from_mut(&mut device_id).cast::<c_void>(),
        )
    };
    // SAFETY: CFStringCreateWithBytes returned a non-null reference owned by this function.
    unsafe { CFRelease(cf_uid.cast::<c_void>()) };
    (status == 0
        && size as usize == std::mem::size_of::<AudioDeviceID>()
        && device_id != kAudioObjectUnknown)
        .then_some(device_id)
}

fn printable_fourcc(value: u32) -> Option<String> {
    let bytes = value.to_be_bytes();
    bytes
        .iter()
        .all(|byte| (b' '..=b'~').contains(byte))
        .then(|| bytes.into_iter().map(char::from).collect())
}

pub(crate) fn inspect_default_output_device() -> Option<OutputDeviceInfo> {
    let id = get_default_device_id(kAudioHardwarePropertyDefaultOutputDevice)?;
    let uid = get_device_uid(id)?;
    let name = get_device_name(id).unwrap_or_else(|| uid.clone());
    let transport = get_device_transport(id);
    let data_source = read_scalar_property(
        id,
        kAudioDevicePropertyDataSource,
        kAudioObjectPropertyScopeOutput,
    )
    .map(u32::from_ne_bytes);
    let jack_connected = read_scalar_property(
        id,
        kAudioDevicePropertyJackIsConnected,
        kAudioObjectPropertyScopeOutput,
    )
    .map(|bytes| u32::from_ne_bytes(bytes) != 0);
    Some(OutputDeviceInfo {
        uid,
        route_kind: classify_output_route(&name, transport, data_source, jack_connected),
        name,
        transport_type: transport.and_then(printable_fourcc),
        data_source: data_source.and_then(printable_fourcc),
        jack_connected,
    })
}

fn list_device_ids() -> Vec<AudioDeviceID> {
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
    let count = (size as usize) / std::mem::size_of::<AudioDeviceID>();
    let mut ids = vec![0u32; count];
    // SAFETY: `ids` has capacity for `count` `AudioDeviceID` elements matching `size` bytes.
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

fn get_input_channel_count(device_id: AudioDeviceID) -> Option<u32> {
    const {
        assert!(std::mem::align_of::<AudioBufferList>() <= std::mem::align_of::<u64>());
    }
    let header_size = std::mem::offset_of!(AudioBufferList, mBuffers);
    let addr = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyStreamConfiguration,
        mScope: kAudioObjectPropertyScopeInput,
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
        return None;
    }
    let alloc_bytes = (size as usize).max(std::mem::size_of::<AudioBufferList>());
    let words = alloc_bytes.div_ceil(std::mem::size_of::<u64>());
    let mut raw = vec![0u64; words];
    let raw_bytes = raw.len() * std::mem::size_of::<u64>();
    // SAFETY: `raw` is 8-byte aligned (>= `align_of::<AudioBufferList>()`) and holds at least
    // `size` bytes for CoreAudio to populate.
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
        return None;
    }
    let max_bufs = (returned - header_size) / std::mem::size_of::<AudioBuffer>();
    let abl_ptr = raw.as_ptr().cast::<AudioBufferList>();
    // SAFETY: `abl_ptr` is 8-byte aligned and points to `returned >= header_size` initialized
    // bytes; using raw pointer projection avoids creating `&AudioBufferList` over the flexible array.
    let num_bufs = unsafe { ptr::addr_of!((*abl_ptr).mNumberBuffers).read() } as usize;
    if num_bufs > max_bufs {
        return None;
    }
    // SAFETY: `num_bufs <= max_bufs` guarantees `num_bufs` `AudioBuffer` elements lie strictly
    // inside the initialized `returned` byte range starting at `mBuffers`.
    let buffers = unsafe {
        let bufs_ptr = ptr::addr_of!((*abl_ptr).mBuffers).cast::<AudioBuffer>();
        std::slice::from_raw_parts(bufs_ptr, num_bufs)
    };
    buffers
        .iter()
        .try_fold(0u32, |sum, b| sum.checked_add(b.mNumberChannels))
}

fn is_aggregate_device(device_id: AudioDeviceID) -> bool {
    get_device_transport(device_id).is_some_and(|transport| {
        transport == kAudioDeviceTransportTypeAggregate
            || transport == kAudioDeviceTransportTypeAutoAggregate
    })
}

fn get_aggregate_sub_device_uids(device_id: AudioDeviceID) -> Vec<String> {
    let mut uids = Vec::new();
    let addr = AudioObjectPropertyAddress {
        mSelector: kAudioAggregateDevicePropertyFullSubDeviceList,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut cf_array: CFArrayRef = ptr::null();
    let mut size = std::mem::size_of::<CFArrayRef>() as u32;
    // SAFETY: `addr`, `size`, and `cf_array` are valid stack pointers matching the `CFArrayRef`
    // output property layout for `kAudioAggregateDevicePropertyFullSubDeviceList`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device_id,
            ptr::from_ref(&addr),
            0,
            ptr::null(),
            ptr::from_mut(&mut size),
            ptr::from_mut(&mut cf_array).cast::<c_void>(),
        )
    };
    if status == 0 && !cf_array.is_null() {
        // SAFETY: `cf_array` is a non-null `CFArray` owned by us; each element is type-checked
        // against `CFStringGetTypeID()` before conversion.
        unsafe {
            let count = CFArrayGetCount(cf_array);
            let string_type_id = CFStringGetTypeID();
            for i in 0..count {
                let elem = CFArrayGetValueAtIndex(cf_array, i);
                if !elem.is_null() && CFGetTypeID(elem) == string_type_id {
                    if let Some(uid) = cfstring_to_string(elem.cast::<__CFString>()) {
                        uids.push(uid);
                    }
                }
            }
            CFRelease(cf_array.cast::<c_void>());
        }
    }

    if !uids.is_empty() {
        return uids;
    }

    let active_addr = AudioObjectPropertyAddress {
        mSelector: kAudioAggregateDevicePropertyActiveSubDeviceList,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut active_size: u32 = 0;
    // SAFETY: `active_addr` and `active_size` are valid stack pointers for size query.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            device_id,
            ptr::from_ref(&active_addr),
            0,
            ptr::null(),
            ptr::from_mut(&mut active_size),
        )
    };
    if status != 0 || active_size == 0 {
        return uids;
    }
    let count = (active_size as usize) / std::mem::size_of::<AudioDeviceID>();
    let mut sub_ids = vec![0u32; count];
    // SAFETY: `sub_ids` has capacity for `count` `AudioDeviceID` elements matching `active_size`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device_id,
            ptr::from_ref(&active_addr),
            0,
            ptr::null(),
            ptr::from_mut(&mut active_size),
            sub_ids.as_mut_ptr().cast::<c_void>(),
        )
    };
    if status == 0 {
        let returned = ((active_size as usize) / std::mem::size_of::<AudioDeviceID>()).min(count);
        for &sub_id in &sub_ids[..returned] {
            if let Some(uid) = get_device_uid(sub_id) {
                uids.push(uid);
            }
        }
    }
    uids
}

fn push_input_device(
    devices: &mut Vec<AudioDeviceInfo>,
    uid: Option<String>,
    name: String,
    is_default_input: bool,
    is_aggregate: bool,
    sub_device_uids: Vec<String>,
) {
    devices.push(AudioDeviceInfo {
        uid: uid.unwrap_or_default(),
        name,
        is_default_input,
        is_aggregate,
        sub_device_uids,
    });
}

pub(crate) fn enumerate_input_devices() -> Vec<AudioDeviceInfo> {
    let default_input_id = get_default_device_id(kAudioHardwarePropertyDefaultInputDevice);
    collect_inputs(
        list_device_ids()
            .into_iter()
            .filter(|&id| is_alive(id))
            .collect(),
        default_input_id,
        get_input_channel_count,
        get_device_name,
        get_device_uid,
        |id| is_aggregate_device(id).then(|| get_aggregate_sub_device_uids(id)),
    )
}

fn collect_inputs(
    ids: Vec<AudioDeviceID>,
    default_input_id: Option<AudioDeviceID>,
    channels: impl Fn(AudioDeviceID) -> Option<u32>,
    device_name: impl Fn(AudioDeviceID) -> Option<String>,
    device_uid: impl Fn(AudioDeviceID) -> Option<String>,
    aggregate_members: impl Fn(AudioDeviceID) -> Option<Vec<String>>,
) -> Vec<AudioDeviceInfo> {
    let mut devices = Vec::new();
    for dev_id in ids {
        match channels(dev_id) {
            None => return Vec::new(),
            Some(0) => continue,
            Some(_) => {}
        }
        let Some(name) = device_name(dev_id).filter(|name| !name.trim().is_empty()) else {
            return Vec::new();
        };
        let uid = device_uid(dev_id);
        let is_default_input = default_input_id == Some(dev_id);
        let members = aggregate_members(dev_id);
        let is_aggregate = members.is_some();
        let sub_device_uids = members.unwrap_or_default();

        push_input_device(
            &mut devices,
            uid,
            name,
            is_default_input,
            is_aggregate,
            sub_device_uids,
        );
    }
    devices
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct InputFormat {
    pub(crate) rate: u32,
    pub(crate) channels: u32,
    flags: u32,
    bits: u32,
    bytes: u32,
}

impl InputFormat {
    pub(crate) fn from_asbd(
        asbd: &coreaudio_sys::AudioStreamBasicDescription,
        nominal: u32,
    ) -> Option<Self> {
        use coreaudio_sys::{
            kAudioFormatFlagIsFloat, kAudioFormatFlagIsNonInterleaved, kAudioFormatLinearPCM,
        };
        let channels = asbd.mChannelsPerFrame;
        let flags = asbd.mFormatFlags;
        let bits = asbd.mBitsPerChannel;
        let bytes = asbd.mBytesPerFrame;
        let packed_channels = if flags & kAudioFormatFlagIsNonInterleaved == 0 {
            channels
        } else {
            1
        };
        if asbd.mFormatID != kAudioFormatLinearPCM
            || !(8_000..=384_000).contains(&nominal)
            || asbd.mSampleRate.to_bits() != f64::from(nominal).to_bits()
            || channels == 0
            || !(1..=64).contains(&bits)
            || (flags & kAudioFormatFlagIsFloat != 0 && !matches!(bits, 32 | 64))
            || bytes.checked_mul(8)? < bits.checked_mul(packed_channels)?
            || asbd.mFramesPerPacket != 1
            || asbd.mBytesPerPacket != bytes
        {
            return None;
        }
        Some(Self {
            rate: nominal,
            channels,
            flags,
            bits,
            bytes,
        })
    }

    pub(crate) fn matches_cpal(self, config: &cpal::SupportedStreamConfig) -> bool {
        let float = self.flags & coreaudio_sys::kAudioFormatFlagIsFloat != 0;
        self.rate == config.sample_rate().0
            && self.channels == u32::from(config.channels())
            && matches!(
                (float, self.bits, config.sample_format()),
                (true, 32, cpal::SampleFormat::F32) | (false, 16, cpal::SampleFormat::I16)
            )
    }
}

pub(crate) fn input_format(uid: &str) -> Option<InputFormat> {
    let id = translate_uid_to_audio_device_id(uid)?;
    let bytes = read_scalar_property::<
        { std::mem::size_of::<coreaudio_sys::AudioStreamBasicDescription>() },
    >(
        id,
        coreaudio_sys::kAudioDevicePropertyStreamFormat,
        kAudioObjectPropertyScopeInput,
    )?;
    // SAFETY: HAL returned exactly one ASBD. Its fields are numeric and the byte array may be unaligned.
    let asbd = unsafe {
        bytes
            .as_ptr()
            .cast::<coreaudio_sys::AudioStreamBasicDescription>()
            .read_unaligned()
    };
    InputFormat::from_asbd(&asbd, get_device_nominal_sample_rate(id)?)
}

#[cfg(test)]
mod input_format_tests {
    use super::*;
    use coreaudio_sys::{
        kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
        AudioStreamBasicDescription,
    };

    /// [TC-AUD-080]
    #[test]
    fn input_format_hardware_layout_distinguishes_channels_and_representation() {
        let mut desc = AudioStreamBasicDescription {
            mSampleRate: 48_000.0,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 32,
            mBytesPerFrame: 8,
            mFramesPerPacket: 1,
            mBytesPerPacket: 8,
            mReserved: 0,
        };
        let stereo = InputFormat::from_asbd(&desc, 48_000).expect("valid stereo PCM");
        assert_eq!(stereo.channels, 2);
        assert!(InputFormat::from_asbd(&desc, 16_000).is_none());
        desc.mChannelsPerFrame = 1;
        desc.mBytesPerFrame = 4;
        desc.mBytesPerPacket = 4;
        let mono = InputFormat::from_asbd(&desc, 48_000).expect("valid mono");
        assert_ne!(mono, stereo);
        desc.mFormatFlags = kAudioFormatFlagIsPacked;
        assert_ne!(
            InputFormat::from_asbd(&desc, 48_000).expect("integer"),
            mono
        );
        desc.mChannelsPerFrame = 0;
        assert!(InputFormat::from_asbd(&desc, 48_000).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::qualify_input_devices;
    use crate::manifest::load_device_manifest;

    fn snapshot(channels: Option<u32>, name: Option<&str>) -> Vec<AudioDeviceInfo> {
        collect_inputs(
            vec![2, 1],
            Some(2),
            |id| if id == 1 { channels } else { Some(1) },
            |id| if id == 1 { name } else { Some("USB") }.map(str::to_owned),
            |id| Some(if id == 1 { "A" } else { "B" }.into()),
            |_| None,
        )
    }

    /// [TC-AUD-066] A missing stream configuration cannot establish name uniqueness.
    #[test]
    fn hal_uid_channel_failure_invalidates_snapshot_until_retry() {
        assert!(snapshot(None, Some("USB")).is_empty());
        let recovered = snapshot(Some(1), Some("USB"));
        assert_eq!(recovered.len(), 2);
        assert!(recovered.iter().all(|mic| mic.name == "USB"));
        let inputs = snapshot(Some(0), None);
        assert_eq!(inputs.len(), 1);
        assert_eq!(inputs[0].uid, "B");
    }

    /// [TC-AUD-066] An unreadable physical name must never become a migration candidate.
    #[test]
    fn hal_uid_name_failure_rejects_placeholder_and_surviving_peer() {
        for name in [None, Some(""), Some("  ")] {
            let inputs = snapshot(Some(1), name);
            assert!(!inputs.iter().any(|mic| mic.name == "未命名麦克风"));
            assert!(inputs.is_empty());
        }
        let recovered = snapshot(Some(1), Some(" USB "));
        assert_eq!(recovered.len(), 2);
        assert_eq!(recovered[1].name, " USB ");
    }

    /// [TC-AUD-066] Missing identities must not hide namesakes or bypass loopback checks.
    #[test]
    fn hal_uid_missing_keeps_physical_namesakes_only() {
        let manifest = load_device_manifest().expect("valid microphone fixture");
        let mut raw = Vec::new();
        for uid in [None, Some("B".to_owned())] {
            push_input_device(&mut raw, uid, " USB ".into(), false, false, vec![]);
        }
        push_input_device(
            &mut raw,
            None,
            manifest.visible_device_name.clone(),
            false,
            false,
            vec![],
        );
        push_input_device(
            &mut raw,
            None,
            "Loop".into(),
            true,
            true,
            vec![manifest.main_device_uid.clone()],
        );
        let qualified = qualify_input_devices(&raw, &manifest);
        let mics = &qualified.physical_mics;
        assert_eq!(mics.len(), 2);
        assert!(mics.iter().all(|mic| mic.name == " USB "));
        assert!(mics[0].uid.is_empty() && !qualified.uid_reliable(&mics[0].uid));
        assert!(mics[1].uid == "B" && qualified.uid_reliable(&mics[1].uid));
        assert!(qualified.default_input_error.is_some());
    }
}
