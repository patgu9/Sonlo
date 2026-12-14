import AppKit
import Foundation

public enum SystemSafetyEvent: Hashable, Sendable {
    case screenUnlocked
    case systemWake
    case userSessionActive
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
    @MainActor private var distributedObservers: [NSObjectProtocol] = []
    @MainActor private var workspaceObservers: [NSObjectProtocol] = []
    @MainActor private var defaultObservers: [NSObjectProtocol] = []

    public init() {}

    @MainActor
    public func start(handler: @escaping @MainActor (SystemSafetyEvent) -> Void) {
        stop()

        let dnc = DistributedNotificationCenter.default()
        let lockObserver = dnc.addObserver(
            forName: Notification.Name("com.apple.screenIsLocked"),
            object: nil,
            queue: .main
        ) { _ in
            Task { @MainActor in
                handler(.screenLocked)
            }
        }
        distributedObservers.append(lockObserver)
        distributedObservers.append(dnc.addObserver(
            forName: Notification.Name("com.apple.screenIsUnlocked"), object: nil, queue: .main
        ) { _ in
            Task { @MainActor in handler(.screenUnlocked) }
        })

        let wsnc = NSWorkspace.shared.notificationCenter
        let sleepObserver = wsnc.addObserver(
            forName: NSWorkspace.willSleepNotification,
            object: nil,
            queue: .main
        ) { _ in
            Task { @MainActor in
                handler(.systemSleep)
            }
        }
        let resignObserver = wsnc.addObserver(
            forName: NSWorkspace.sessionDidResignActiveNotification,
            object: nil,
            queue: .main
        ) { _ in
            Task { @MainActor in
                handler(.userSessionResigned)
            }
        }
        let wakeObserver = wsnc.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: .main
        ) { _ in
            Task { @MainActor in handler(.systemWake) }
        }
        let activeObserver = wsnc.addObserver(
            forName: NSWorkspace.sessionDidBecomeActiveNotification, object: nil, queue: .main
        ) { _ in
            Task { @MainActor in handler(.userSessionActive) }
        }
        workspaceObservers.append(contentsOf: [sleepObserver, resignObserver, wakeObserver, activeObserver])

        let nc = NotificationCenter.default
        let terminateObserver = nc.addObserver(
            forName: NSApplication.willTerminateNotification,
            object: nil,
            queue: .main
        ) { _ in
            Task { @MainActor in
                handler(.appWillTerminate)
            }
        }
        defaultObservers.append(terminateObserver)
    }

    @MainActor
    public func stop() {
        let dnc = DistributedNotificationCenter.default()
        for observer in distributedObservers {
            dnc.removeObserver(observer)
        }
        distributedObservers.removeAll()

        let wsnc = NSWorkspace.shared.notificationCenter
        for observer in workspaceObservers {
            wsnc.removeObserver(observer)
        }
        workspaceObservers.removeAll()

        let nc = NotificationCenter.default
        for observer in defaultObservers {
            nc.removeObserver(observer)
        }
        defaultObservers.removeAll()
    }
}
