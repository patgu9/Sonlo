import AppKit
import CoreAudio

@MainActor
enum MeetingProcessActivity {
    typealias PropertyRead = (AudioObjectID, AudioObjectPropertySelector, pid_t?) ->
        (status: OSStatus, size: UInt32, value: UInt32)

    static func snapshot() -> MeetingSnapshot? {
        guard #available(macOS 14.2, *) else { return nil }
        return snapshot(pids: { bundle in
            NSRunningApplication.runningApplications(withBundleIdentifier: bundle).map(\.processIdentifier)
        }, read: readProperty)
    }

    @available(macOS 14.2, *)
    static func snapshot(pids: (String) -> [pid_t], read: PropertyRead) -> MeetingSnapshot? {
        func value(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector, pid: pid_t? = nil) -> UInt32? {
            let result = read(object, selector, pid)
            guard result.status == noErr, result.size == MemoryLayout<UInt32>.size else { return nil }
            return result.value
        }

        var result: MeetingSnapshot = [:]
        for bundle in ["us.zoom.xos", "com.microsoft.teams2"] {
            for pid in pids(bundle) {
                guard pid > 0, let object = value(
                    AudioObjectID(kAudioObjectSystemObject),
                    kAudioHardwarePropertyTranslatePIDToProcessObject,
                    pid: pid
                ) else { return nil }
                if object == kAudioObjectUnknown {
                    result[pid] = MeetingActivity(input: false, output: false)
                    continue
                }
                guard let input = value(object, kAudioProcessPropertyIsRunningInput), input <= 1,
                      let output = value(object, kAudioProcessPropertyIsRunningOutput), output <= 1
                else { return nil }
                result[pid] = MeetingActivity(input: input == 1, output: output == 1)
            }
        }
        return result
    }

    private static func readProperty(
        _ object: AudioObjectID, _ selector: AudioObjectPropertySelector, _ pid: pid_t?
    ) -> (OSStatus, UInt32, UInt32) {
        var address = AudioObjectPropertyAddress(
            mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain
        )
        var size = UInt32(MemoryLayout<UInt32>.size)
        var value: UInt32 = 0
        let status: OSStatus
        if var pid {
            status = AudioObjectGetPropertyData(
                object, &address, UInt32(MemoryLayout<pid_t>.size), &pid, &size, &value
            )
        } else {
            status = AudioObjectGetPropertyData(object, &address, 0, nil, &size, &value)
        }
        return (status, size, value)
    }
}
