import AppKit
import AVFoundation
import Foundation

public enum MicrophoneAuthorizationState: String, Equatable, Sendable {
    case notDetermined
    case authorized
    case denied
    case restricted

    public var chineseLabel: String {
        switch self {
        case .notDetermined:
            return "未请求"
        case .authorized:
            return "已授权"
        case .denied:
            return "已拒绝"
        case .restricted:
            return "受系统限制"
        }
    }
}

public protocol MicrophonePermissionProviding: Sendable {
    func authorizationState() -> MicrophoneAuthorizationState
    func requestAccess() async -> Bool
    func openSystemSettings()
}

public final class SystemMicrophonePermissionProvider: MicrophonePermissionProviding, @unchecked Sendable {
    public init() {}

    public func authorizationState() -> MicrophoneAuthorizationState {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized:
            return .authorized
        case .notDetermined:
            return .notDetermined
        case .denied:
            return .denied
        case .restricted:
            return .restricted
        @unknown default:
            return .denied
        }
    }

    public func requestAccess() async -> Bool {
        await withCheckedContinuation { continuation in
            AVCaptureDevice.requestAccess(for: .audio) { granted in
                continuation.resume(returning: granted)
            }
        }
    }

    public func openSystemSettings() {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") else {
            return
        }
        DispatchQueue.main.async {
            NSWorkspace.shared.open(url)
        }
    }
}
