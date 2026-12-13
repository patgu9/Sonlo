import Foundation

public enum MicrophoneAuthorizationState: String, Equatable, Sendable {
    case notDetermined
    case authorized
    case denied
    case restricted

    public var chineseLabel: String {
        ""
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
        .notDetermined
    }

    public func requestAccess() async -> Bool {
        false
    }

    public func openSystemSettings() {}
}
