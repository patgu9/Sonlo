import CoreAudio
import Foundation
import Testing
@testable import SonloMacCore

@MainActor
struct MeetingCandidateTests {
    private let duplex = MeetingActivity(input: true, output: true)
    private let input = MeetingActivity(input: true, output: false)
    private let output = MeetingActivity(input: false, output: true)
    private let idle = MeetingActivity(input: false, output: false)

    @Test func oneWayAndSplitProcessesStayInactive() {
        for snapshot in [[1: idle], [1: input], [1: output], [1: input, 2: output]] as [MeetingSnapshot] {
            let trace = Trace()
            trace.start(snapshot)
            trace.advance(60, snapshot)
            #expect(trace.events == [.inactive])
        }
    }

    @Test func changingProcessesAndInterruptedDuplexRestartQualification() {
        let trace = Trace()
        trace.start([1: duplex])
        trace.advance(6, [1: duplex])
        trace.advance(6, [2: duplex])
        #expect(trace.events == [.inactive])
        trace.advance(2, [2: output])
        trace.advance(2, [2: duplex])
        trace.advance(9, [2: duplex])
        #expect(trace.events == [.inactive])
        trace.advance(1, [2: duplex])
        #expect(trace.events == [.inactive, .candidate])
    }

    @Test func muteAndBriefOutputLossKeepOneCandidateUntilThirtySecondsOfLoss() {
        let trace = Trace()
        trace.start([1: duplex])
        trace.advance(9, [1: duplex])
        #expect(trace.events == [.inactive])
        trace.advance(1, [1: duplex])
        #expect(trace.events == [.inactive, .candidate])
        trace.advance(2, [1: duplex])
        trace.advance(60, [1: output])
        trace.advance(2, [1: duplex])
        trace.advance(2, [1: idle])
        trace.advance(29, [1: idle])
        trace.advance(1, [1: output])
        trace.advance(2, [1: input, 2: output])
        trace.advance(29, [1: input, 2: output])
        #expect(trace.events == [.inactive, .candidate])
        trace.advance(1, [1: input, 2: output])
        #expect(trace.events == [.inactive, .candidate, .inactive])
        trace.advance(2, [1: duplex])
        trace.advance(10, [1: duplex])
        #expect(trace.events == [.inactive, .candidate, .inactive, .candidate])
    }

    @Test func failedReadClearsCandidateAndRecoveryNeedsTenFreshSeconds() {
        let trace = Trace()
        trace.start([1: duplex])
        trace.advance(10, [1: duplex])
        trace.advance(4, nil)
        #expect(trace.events == [.inactive, .candidate, .unknown])
        trace.advance(2, [1: duplex])
        trace.advance(9, [1: duplex])
        #expect(trace.events == [.inactive, .candidate, .unknown, .inactive])
        trace.advance(1, [1: duplex])
        #expect(trace.events == [.inactive, .candidate, .unknown, .inactive, .candidate])
    }

    @Test func delayOverSixSecondsDiscardsBothPendingAndActiveEvidence() {
        let trace = Trace()
        trace.start([1: duplex])
        trace.advance(4, [1: duplex])
        trace.tick(7, [1: duplex])
        #expect(trace.events == [.inactive])
        trace.advance(4, [1: duplex])
        trace.tick(6, [1: duplex])
        #expect(trace.events == [.inactive, .candidate])
        trace.tick(7, [1: output])
        #expect(trace.events == [.inactive, .candidate, .inactive])
    }

    @Test func exitEndsImmediatelyAndStoppedMonitorDoesNotReadOrReuseEvidence() {
        let trace = Trace()
        _ = trace.monitor
        #expect(trace.reads == 0)
        #expect(trace.timer.pending == nil)
        trace.start([1: duplex])
        #expect(trace.reads == 1)
        #expect(trace.timer.delay == 2)
        trace.advance(10, [1: duplex])
        trace.advance(2, [:])
        #expect(trace.events == [.inactive, .candidate, .inactive])
        trace.advance(8, [1: duplex])
        let reads = trace.reads
        let oldAction = trace.timer.pending
        trace.monitor.stop()
        #expect(trace.timer.pending == nil)
        oldAction?()
        #expect(trace.reads == reads)
        trace.start([1: duplex])
        trace.advance(9, [1: duplex])
        #expect(trace.events == [.inactive, .candidate, .inactive, .inactive])
        trace.advance(1, [1: duplex])
        #expect(trace.events.last == .candidate)
    }

    @Test func handlerCanStopDuringFirstUnknownNotification() {
        let trace = Trace()
        trace.monitor.start { state in
            trace.events.append(state)
            trace.monitor.stop()
        }
        #expect(trace.events == [.unknown])
        #expect(trace.timer.pending == nil)
    }

    @Test func adapterLimitsDiscoveryAndReadsFlagsFromEachTranslatedObject() {
        guard #available(macOS 14.2, *) else { return }
        var bundles = Set<String>()
        let snapshot = MeetingProcessActivity.snapshot { bundle in
            bundles.insert(bundle)
            return bundle == "us.zoom.xos" ? [11, 12] : [13]
        } read: { object, selector, pid in
            switch (object, selector, pid) {
            case (AudioObjectID(kAudioObjectSystemObject), kAudioHardwarePropertyTranslatePIDToProcessObject, 11):
                return (0, 4, 101)
            case (AudioObjectID(kAudioObjectSystemObject), kAudioHardwarePropertyTranslatePIDToProcessObject, 12):
                return (0, 4, 102)
            case (AudioObjectID(kAudioObjectSystemObject), kAudioHardwarePropertyTranslatePIDToProcessObject, 13):
                return (0, 4, 0)
            case (101, kAudioProcessPropertyIsRunningInput, nil), (102, kAudioProcessPropertyIsRunningOutput, nil):
                return (0, 4, 1)
            case (102, kAudioProcessPropertyIsRunningInput, nil), (101, kAudioProcessPropertyIsRunningOutput, nil):
                return (0, 4, 0)
            default:
                return (-1, 0, 0)
            }
        }
        #expect(bundles == ["us.zoom.xos", "com.microsoft.teams2"])
        #expect(snapshot == [11: input, 12: output, 13: idle])
    }

    @Test func adapterRejectsFailedOrTruncatedProperties() {
        guard #available(macOS 14.2, *) else { return }
        for failed in [kAudioHardwarePropertyTranslatePIDToProcessObject,
                       kAudioProcessPropertyIsRunningInput, kAudioProcessPropertyIsRunningOutput] {
            for bad in [(OSStatus(-1), UInt32(4), UInt32(1)), (0, 2, 1)] {
                let snapshot = MeetingProcessActivity.snapshot(pids: { _ in [11] }) { _, selector, _ in
                    selector == failed ? bad : (0, 4, 1)
                }
                #expect(snapshot == nil)
            }
        }
    }
}

@MainActor
private final class MeetingTimer: LingerTimerScheduling {
    var pending: (@MainActor () -> Void)?
    var delay: TimeInterval?

    func schedule(after seconds: TimeInterval, action: @escaping @MainActor () -> Void) {
        delay = seconds
        pending = action
    }

    func cancel() {
        pending = nil
    }
}

@MainActor
private final class Trace {
    let timer = MeetingTimer()
    var reads = 0
    var events: [MeetingCandidateState] = []
    private var time = ContinuousClock.now
    private var snapshot: MeetingSnapshot?
    lazy var monitor = MeetingCandidateMonitor(
        activity: { [unowned self] in
            reads += 1
            return snapshot
        },
        now: { [unowned self] in time },
        scheduler: timer
    )

    func start(_ snapshot: MeetingSnapshot) {
        self.snapshot = snapshot
        monitor.start { [weak self] in self?.events.append($0) }
    }

    func tick(_ seconds: Int, _ snapshot: MeetingSnapshot?) {
        self.snapshot = snapshot
        time += .seconds(seconds)
        let action = timer.pending
        timer.pending = nil
        action?()
    }

    func advance(_ seconds: Int, _ snapshot: MeetingSnapshot?) {
        for elapsed in stride(from: 0, to: seconds, by: 2) {
            tick(min(2, seconds - elapsed), snapshot)
        }
    }
}
