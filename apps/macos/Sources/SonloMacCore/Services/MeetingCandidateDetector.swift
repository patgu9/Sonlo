import Foundation

enum MeetingCandidateState: Equatable {
    case unknown, inactive, candidate
}

struct MeetingActivity: Equatable {
    let input: Bool
    let output: Bool
}

typealias MeetingSnapshot = [pid_t: MeetingActivity]

struct MeetingCandidateDetector {
    private enum Progress {
        case qualifying(since: ContinuousClock.Instant)
        case active(outputLostAt: ContinuousClock.Instant?)
    }

    private var progress: [pid_t: Progress] = [:]
    private var lastSample: ContinuousClock.Instant?

    mutating func observe(_ snapshot: MeetingSnapshot?, at now: ContinuousClock.Instant) -> MeetingCandidateState {
        guard let snapshot else {
            self = MeetingCandidateDetector()
            return .unknown
        }
        if let lastSample, now - lastSample > .seconds(6) {
            progress.removeAll()
        }
        lastSample = now
        var next: [pid_t: Progress] = [:]
        var state = MeetingCandidateState.inactive
        for (pid, activity) in snapshot {
            switch progress[pid] {
            case .active(let lostAt):
                let loss = activity.output ? nil : (lostAt ?? now)
                if let loss, now - loss >= .seconds(30) { continue }
                next[pid] = .active(outputLostAt: loss)
                state = .candidate
            case .qualifying(let since) where activity.input && activity.output:
                if now - since >= .seconds(10) {
                    next[pid] = .active(outputLostAt: nil)
                    state = .candidate
                } else {
                    next[pid] = .qualifying(since: since)
                }
            default:
                if activity.input && activity.output {
                    next[pid] = .qualifying(since: now)
                }
            }
        }
        progress = next
        return state
    }
}
