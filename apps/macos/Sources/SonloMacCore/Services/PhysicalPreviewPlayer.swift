import AVFoundation
import CoreAudio
import Observation

struct AudioOutputDeviceInfo: Equatable, Sendable {
    let deviceID: UInt32
    let uid: String
    let name: String
    let transportType: UInt32

    var isVirtualOrAggregate: Bool {
        transportType == kAudioDeviceTransportTypeVirtual || transportType == kAudioDeviceTransportTypeAggregate
    }

    var isSonloVirtualMic: Bool {
        let identity = (uid + name).lowercased().filter { $0.isLetter || $0.isNumber }
        return identity.contains("sonlovirtualmic") || identity.contains("blackhole")
    }

    var isPhysical: Bool {
        guard deviceID != kAudioObjectUnknown, !uid.isEmpty, !name.isEmpty,
              !isVirtualOrAggregate, !isSonloVirtualMic else { return false }
        switch transportType {
        case kAudioDeviceTransportTypeBuiltIn, kAudioDeviceTransportTypeBluetooth, kAudioDeviceTransportTypeBluetoothLE,
             kAudioDeviceTransportTypeUSB, kAudioDeviceTransportTypeThunderbolt, kAudioDeviceTransportTypeDisplayPort,
             kAudioDeviceTransportTypeHDMI, kAudioDeviceTransportTypePCI, kAudioDeviceTransportTypeFireWire,
             kAudioDeviceTransportTypeAVB: return true
        default: return false
        }
    }
}

@MainActor protocol AudioOutputRouteChecking: Sendable {
    func verifiedPhysicalOutputDevice() -> AudioOutputDeviceInfo?
    func observe(_ handler: @escaping @MainActor @Sendable () -> Void) throws -> () -> Void
}

@MainActor protocol AudioSamplePlaying: AnyObject {
    func play(_ data: Data, deviceID: UInt32, completion: @escaping @MainActor @Sendable () -> Void) throws
    func stop()
}

enum PreviewStopReason { case ptt, screenLock, pageExit, windowClosed, voiceSwitch, sleep, quit, sessionStarted }

@MainActor final class PreviewPlaybackCoordinator {
    static let shared = PreviewPlaybackCoordinator()
    private var current: UUID?
    private var interrupt: (() -> Void)?

    func claim(_ owner: UUID, interrupt: @escaping () -> Void) {
        self.interrupt?()
        current = owner
        self.interrupt = interrupt
    }

    func release(_ owner: UUID) {
        guard current == owner else { return }
        current = nil
        interrupt = nil
    }

    func stop(_ reason: PreviewStopReason) {
        let cancel = interrupt
        current = nil
        interrupt = nil
        cancel?()
    }
}

private struct SystemOutputRoute: AudioOutputRouteChecking {
    private let system = AudioObjectID(kAudioObjectSystemObject)

    private func address(_ selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
                                   mElement: kAudioObjectPropertyElementMain)
    }

    private func number(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector) -> UInt32? {
        var property = address(selector)
        var value: UInt32 = 0
        var size = UInt32(MemoryLayout.size(ofValue: value))
        guard AudioObjectGetPropertyData(object, &property, 0, nil, &size, &value) == noErr else { return nil }
        return value
    }

    private func string(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector) -> String? {
        var property = address(selector)
        var value: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout.size(ofValue: value))
        guard AudioObjectGetPropertyData(object, &property, 0, nil, &size, &value) == noErr else { return nil }
        return value?.takeRetainedValue() as String?
    }

    func verifiedPhysicalOutputDevice() -> AudioOutputDeviceInfo? {
        guard let id = number(system, kAudioHardwarePropertyDefaultOutputDevice),
              let transport = number(id, kAudioDevicePropertyTransportType),
              let uid = string(id, kAudioDevicePropertyDeviceUID),
              let name = string(id, kAudioObjectPropertyName) else { return nil }
        let device = AudioOutputDeviceInfo(deviceID: id, uid: uid, name: name, transportType: transport)
        return device.isPhysical ? device : nil
    }

    func observe(_ handler: @escaping @MainActor @Sendable () -> Void) throws -> () -> Void {
        var property = address(kAudioHardwarePropertyDefaultOutputDevice)
        let listener: AudioObjectPropertyListenerBlock = { _, _ in
            MainActor.assumeIsolated { handler() }
        }
        guard AudioObjectAddPropertyListenerBlock(system, &property, .main, listener) == noErr
        else { throw VoiceCatalogError.unavailable }
        return { AudioObjectRemovePropertyListenerBlock(system, &property, .main, listener) }
    }
}

@MainActor private final class DeviceSamplePlayer: AudioSamplePlaying {
    private var engine: AVAudioEngine?
    private var player: AVAudioPlayerNode?

    func play(_ data: Data, deviceID: UInt32, completion: @escaping @MainActor @Sendable () -> Void) throws {
        let samples = try VoiceWAV.pcm(data)
        let frames = AVAudioFrameCount(samples.count / 2)
        let engine = AVAudioEngine()
        let player = AVAudioPlayerNode()
        guard let unit = engine.outputNode.audioUnit,
              let format = AVAudioFormat(standardFormatWithSampleRate: 24000, channels: 1),
              let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frames),
              let channel = buffer.floatChannelData?[0] else { throw VoiceCatalogError.unavailable }
        buffer.frameLength = frames
        samples.withUnsafeBytes { bytes in
            for index in 0..<Int(frames) {
                let sample = bytes.loadUnaligned(fromByteOffset: 2 * index, as: Int16.self)
                channel[index] = Float(Int16(littleEndian: sample)) / 32768
            }
        }
        var target = deviceID
        var size = UInt32(MemoryLayout.size(ofValue: target))
        guard AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global,
                                   0, &target, size) == noErr else { throw VoiceCatalogError.unavailable }
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: format)
        self.engine = engine
        self.player = player
        try engine.start()
        target = kAudioObjectUnknown
        guard AudioUnitGetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global,
                                   0, &target, &size) == noErr, target == deviceID
        else { throw VoiceCatalogError.unavailable }
        player.scheduleBuffer(buffer, completionCallbackType: .dataPlayedBack) { _ in
            Task { @MainActor in completion() }
        }
        player.play()
    }

    func stop() {
        player?.stop()
        engine?.stop()
        player = nil
        engine = nil
    }
}

@MainActor @Observable final class PhysicalPreviewPlayer {
    private let routeChecker: any AudioOutputRouteChecking
    private let player: any AudioSamplePlaying
    private let coordinator: PreviewPlaybackCoordinator
    private let owner = UUID()
    private var generation = UUID()
    private var observer: (() -> Void)?
    private var rendering: Task<Void, Never>?
    private var artifact: URL?
    private(set) var errorMessage: String?
    private(set) var active = false

    init(routeChecker: any AudioOutputRouteChecking = SystemOutputRoute(),
         player: any AudioSamplePlaying = DeviceSamplePlayer(),
         coordinator: PreviewPlaybackCoordinator = .shared) {
        self.routeChecker = routeChecker
        self.player = player
        self.coordinator = coordinator
    }

    func play(data: Data, isSessionRunning: Bool, isPTTPressed: Bool, temporaryFile: URL? = nil) {
        guard let route = begin(isSessionRunning, isPTTPressed) else {
            if let temporaryFile { PersonalVoiceClient.removePreview(temporaryFile) }
            return
        }
        artifact = temporaryFile
        start(data, route: route)
    }

    func reportMissingSample() {
        errorMessage = "无法读取内置样音，请重新试听转换前的声音。"
    }

    func playConverted(isSessionRunning: Bool, isPTTPressed: Bool,
                       render: @escaping @Sendable () async throws -> URL) {
        guard let route = begin(isSessionRunning, isPTTPressed) else { return }
        let token = generation
        rendering = Task { [weak self] in
            do {
                let file = try await render()
                guard let self, generation == token else {
                    PersonalVoiceClient.removePreview(file)
                    return
                }
                artifact = file
                start(try Data(contentsOf: file), route: route)
            } catch {
                guard let self, generation == token else { return }
                stop()
                errorMessage = "无法生成试听音频，请重试。"
            }
        }
    }

    private func begin(_ running: Bool, _ pressed: Bool) -> AudioOutputDeviceInfo? {
        stop()
        guard !running, !pressed else {
            errorMessage = "请先结束翻译会话并松开说话快捷键，再试听。"
            return nil
        }
        let token = generation
        do {
            observer = try routeChecker.observe { [weak self] in
                guard let self, generation == token else { return }
                stop()
                errorMessage = "试听已停止。请确认耳机或扬声器已连接，再重新试听。"
            }
            guard let device = routeChecker.verifiedPhysicalOutputDevice(), device.isPhysical
            else { throw VoiceCatalogError.unavailable }
            coordinator.claim(owner) { [weak self] in self?.stop() }
            active = true
            return device
        } catch {
            stop()
            errorMessage = "为避免试听声音进入会议，禁止使用虚拟或聚合输出设备。请选择实体耳机或扬声器。"
            return nil
        }
    }

    private func start(_ data: Data, route: AudioOutputDeviceInfo) {
        let token = generation
        do {
            guard routeChecker.verifiedPhysicalOutputDevice() == route else { throw VoiceCatalogError.unavailable }
            try player.play(data, deviceID: route.deviceID) { [weak self] in
                guard let self, generation == token else { return }
                stop()
            }
        } catch {
            stop()
            errorMessage = "无法通过所选耳机或扬声器安全试听，请检查输出设备。"
        }
    }

    func stop() {
        generation = UUID()
        coordinator.release(owner)
        rendering?.cancel()
        rendering = nil
        player.stop()
        observer?()
        observer = nil
        if let artifact { PersonalVoiceClient.removePreview(artifact) }
        artifact = nil
        active = false
        errorMessage = nil
    }
}
