import Foundation

struct AudioOutputDeviceInfo: Equatable, Sendable {
    let deviceID: UInt32
    let uid: String
    let name: String
    let transportType: UInt32
}

@MainActor protocol AudioOutputRouteChecking: Sendable {
    func verifiedPhysicalOutputDevice() -> AudioOutputDeviceInfo?
    func observe(_ handler: @escaping @MainActor @Sendable () -> Void) throws -> () -> Void
}

@MainActor protocol AudioSamplePlaying: AnyObject {
    func play(_ data: Data, deviceID: UInt32, completion: @escaping @MainActor @Sendable () -> Void) throws
    func stop()
}

enum PreviewStopReason { case ptt, screenLock, pageExit, windowClosed }

@MainActor final class PreviewPlaybackCoordinator {
    static let shared = PreviewPlaybackCoordinator()
    func stop(_ reason: PreviewStopReason) {}
}

@MainActor final class PhysicalPreviewPlayer {
    var errorMessage: String?
    init(routeChecker: any AudioOutputRouteChecking, player: any AudioSamplePlaying, coordinator: PreviewPlaybackCoordinator) {}
    func play(data: Data, isSessionRunning: Bool, isPTTPressed: Bool) {}
    func stop() {}
}
