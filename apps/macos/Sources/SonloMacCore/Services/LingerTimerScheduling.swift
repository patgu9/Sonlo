import Foundation

@MainActor
public protocol LingerTimerScheduling: AnyObject {
    func schedule(after seconds: TimeInterval, action: @escaping @MainActor () -> Void)
    func cancel()
}

@MainActor
public final class MainQueueLingerTimerScheduler: LingerTimerScheduling {
    private var pendingTask: Task<Void, Never>?

    public init() {}

    public func schedule(after seconds: TimeInterval, action: @escaping @MainActor () -> Void) {
        cancel()
        let clampedSeconds = max(0, seconds)
        pendingTask = Task { @MainActor [weak self] in
            let nanoseconds = UInt64(clampedSeconds * 1_000_000_000)
            try? await Task.sleep(nanoseconds: nanoseconds)
            guard !Task.isCancelled else { return }
            self?.pendingTask = nil
            action()
        }
    }

    public func cancel() {
        pendingTask?.cancel()
        pendingTask = nil
    }
}
