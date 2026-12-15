import Foundation

@MainActor
final class MeetingCandidateMonitor {
    private let activity: @MainActor () -> MeetingSnapshot?
    private let now: @MainActor () -> ContinuousClock.Instant
    private let scheduler: any LingerTimerScheduling
    private var generation: UInt64 = 0
    private var detector = MeetingCandidateDetector()
    private var handler: (@MainActor (MeetingCandidateState) -> Void)?
    private var lastState: MeetingCandidateState?

    init(
        activity: @escaping @MainActor () -> MeetingSnapshot? = MeetingProcessActivity.snapshot,
        now: @escaping @MainActor () -> ContinuousClock.Instant = { ContinuousClock.now },
        scheduler: any LingerTimerScheduling = MainQueueLingerTimerScheduler()
    ) {
        self.activity = activity
        self.now = now
        self.scheduler = scheduler
    }

    func start(handler: @escaping @MainActor (MeetingCandidateState) -> Void) {
        stop()
        self.handler = handler
        sample()
    }

    func stop() {
        generation += 1
        handler = nil
        scheduler.cancel()
        detector = MeetingCandidateDetector()
        lastState = nil
    }

    private func sample() {
        guard let handler else { return }
        let state = detector.observe(activity(), at: now())
        scheduler.schedule(after: 2) { [weak self, generation] in
            guard let self, self.generation == generation else { return }
            self.sample()
        }
        guard state != lastState else { return }
        lastState = state
        handler(state)
    }
}
