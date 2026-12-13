import Foundation

public enum SystemSafetyEvent: Equatable, Sendable {
    case screenLocked
    case systemSleep
    case userSessionResigned
    case appWillTerminate
}

public protocol SystemLifecycleMonitoring: AnyObject {
    @MainActor func start(handler: @escaping @MainActor (SystemSafetyEvent) -> Void)
    @MainActor func stop()
}

public final class SystemLifecycleMonitor: SystemLifecycleMonitoring {
    public init() {}

    @MainActor
    public func start(handler: @escaping @MainActor (SystemSafetyEvent) -> Void) {}

    @MainActor
    public func stop() {}
}
