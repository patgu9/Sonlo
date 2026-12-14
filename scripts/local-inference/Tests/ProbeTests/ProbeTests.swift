import XCTest
@testable import LocalInference

final class ProbeTests: XCTestCase {
    let binary = Bundle(for: ProbeTests.self).bundleURL.deletingLastPathComponent()
        .appendingPathComponent("LocalInference")
    let input = Data(repeating: 42, count: 480000)

    func test_stats_alternatingPairs_useNearestRank() {
        XCTAssertEqual((1...6).map { order($0).joined() }, ["AB","BA","AB","BA","AB","BA"])
        let s = Stats((1...60).reversed().map(Double.init))
        XCTAssertEqual(s.p50, 30)
        XCTAssertEqual(s.p95, 57)
        XCTAssertEqual(s.p99, 60)
    }

    func test_frame_invalidHeader_rejectsBeforePayload() throws {
        let valid = Data([1,0,0,0,7,0,8,242,192])
        XCTAssertEqual(try header(valid, id: 7), 586432)
        XCTAssertThrowsError(try header(valid.dropLast(), id: 7))
        XCTAssertThrowsError(try header(valid, id: 8))
        XCTAssertThrowsError(try header(Data([99]) + valid.dropFirst(), id: 7))
        XCTAssertThrowsError(try header(valid.dropLast() + [193], id: 7))
    }

    func test_worker_crash_reapsAndRestarts() throws {
        for _ in 0..<2 {
            let peer = try Peer(binary, ["worker", "--transport-only"])
            let result = try peer.request(input, seconds: 3)
            XCTAssertEqual(result.count, 586432)
            XCTAssertEqual(result.prefix(input.count), input)
            let pid = peer.pid
            try peer.crash()
            assertGone(pid)
        }
    }

    func test_worker_missingModel_failsClosed() throws {
        let peer = try Peer(binary, ["worker", "--model", "/dev/null/missing.mlmodelc"])
        XCTAssertThrowsError(try peer.request(input, seconds: 3)) {
            XCTAssertEqual($0 as? Failure, .model)
        }
        assertGone(peer.pid)
    }

    func test_model_loadFailure_reachesSupervisor() throws {
        for role in ["worker", "A", "B"] {
            let peer = try Peer(binary, [role, "--model", "/dev/null/missing.mlmodelc"])
            XCTAssertThrowsError(try peer.request(seconds: 3, op: role == "worker" ? .load : .first,
                                                  receiveOnly: role != "worker")) {
                XCTAssertEqual($0 as? Failure, .model)
            }
            assertGone(peer.pid)
        }
    }

    func test_pipe_stoppedOrTruncated_reapsOnError() throws {
        for (script, failure) in [("kill -STOP $$", Failure.timeout),
            (#"dd bs=1 count=10 >/dev/null 2>/dev/null; printf '\001\000\000\000\001\000\010\362\300x'; exit"#, .frame)] {
            let peer = try Peer(URL(fileURLWithPath: "/bin/sh"), ["-c", script])
            XCTAssertThrowsError(try peer.request(Data([1]), seconds: 1)) {
                XCTAssertEqual($0 as? Failure, failure)
            }
            assertGone(peer.pid)
        }
    }

    func test_bench_transfer_reportsPairedRecovery() throws {
        let task = Process()
        task.executableURL = binary
        task.arguments = ["bench", "--transport-only"]
        let bytes = try capture(task, seconds: 60)
        XCTAssertEqual(task.terminationStatus, 0)
        XCTAssertFalse(bytes.isEmpty)
        let report = try XCTUnwrap(try? JSONSerialization.jsonObject(with: bytes) as? [String: Any])
        XCTAssertEqual(report["mode"] as? String, "transfer-only")
        XCTAssertNil(report["modelSHA256"])
        XCTAssertEqual((report["pairedBMinusAMs"] as? [[String: Any]])?.count, 6)
        let trials = try XCTUnwrap(report["trials"] as? [[String: Any]])
        XCTAssertEqual(trials.compactMap { $0["side"] as? String }.joined(), "ABBAABBAABBA")
        for trial in trials {
            for key in ["beforeSampling", "afterSampling", "beforeIdle", "afterIdle", "beforeUnload", "released"] {
                let snapshot = try XCTUnwrap(trial[key] as? [String: Any])
                XCTAssertNotNil(snapshot["host"])
                XCTAssertEqual(snapshot["worker"] != nil, trial["side"] as? String == "B")
            }
            XCTAssertEqual((trial["warmMs"] as? [Double])?.count, 10)
            XCTAssertEqual(trial["reaped"] as? Bool, true)
            XCTAssertEqual(trial["recoveryDigest"] as? String, try XCTUnwrap(trial["digest"] as? String))
            XCTAssertEqual(trial["hostSurvived"] as? Bool, trial["side"] as? String == "B")
        }
    }

    func assertGone(_ pid: pid_t) {
        XCTAssertGreaterThan(pid, 0)
        guard pid > 0 else { return }
        XCTAssertEqual(kill(pid, 0), -1)
        XCTAssertEqual(errno, ESRCH)
    }
}

extension ProbeTests {
    func test_capture_fullPipeAndStoppedChild_drainsAndReaps() throws {
        let output = Process()
        output.executableURL = URL(fileURLWithPath: "/bin/dd")
        output.arguments = ["if=/dev/zero", "bs=65536", "count=4"]
        XCTAssertEqual(try capture(output, seconds: 3), Data(count: 262144))
        assertGone(output.processIdentifier)
        let stopped = Process()
        stopped.executableURL = URL(fileURLWithPath: "/bin/sh")
        stopped.arguments = ["-c", "exec 1>&-; kill -STOP $$"]
        XCTAssertThrowsError(try capture(stopped, seconds: 1)) {
            XCTAssertEqual($0 as? Failure, .timeout)
        }
        assertGone(stopped.processIdentifier)
    }

    func test_control_badReplies_failClosedAndReap() throws {
        for (op, body, failure) in [(2, "x", Failure.frame), (3, "", .frame), (8, "invalid", .frame),
                                    (8, "timeout", .timeout), (8, "model", .model)] {
            let script = #"dd bs=1 count=9 >/dev/null 2>/dev/null; printf '\0\#(op == 8 ? "10" : "0" + String(op))\000\000\000\001\000\000\000\00\#(body.count)\#(body)'"#
            let peer = try Peer(URL(fileURLWithPath: "/bin/sh"), ["-c", script])
            XCTAssertThrowsError(try peer.request(seconds: 3, op: .load)) {
                XCTAssertEqual($0 as? Failure, failure)
            }
            assertGone(peer.pid)
        }
    }

    func test_event_invalidPayloadOrSequence_rejectsAndReaps() throws {
        for (op, script) in [(Op.first, #"printf '\006\000\000\000\001\000\000\000\001x'"#),
                             (.report, #"printf '\007\000\000\000\001\000\000\000\001x'"#),
                             (.predict, #"printf '\001\000\000\000\001\000\000\000\001x'"#),
                             (.load, #"printf '\002\000\000\000\002\000\000\000\000'"#),
                             (.error, #"printf '\010\000\000\000\001\000\000\000\005m'"#)] {
            let peer = try Peer(URL(fileURLWithPath: "/bin/sh"), ["-c", script])
            XCTAssertThrowsError(try peer.request(seconds: 3, op: op, receiveOnly: true)) {
                XCTAssertEqual($0 as? Failure, .frame)
            }
            assertGone(peer.pid)
        }
    }

    func test_launch_missingExecutable_returnsProcessFailure() {
        XCTAssertThrowsError(try Peer(URL(fileURLWithPath: "/dev/null/missing"), [])) {
            XCTAssertEqual($0 as? Failure, .process)
        }
    }

    func test_recovery_invalidOrValidOutput_checksBeforeTiming() throws {
        var trial = try Trial(side: "A", hostPID: 1, workerPID: nil, before: Snapshot(host: Usage(), worker: nil))
        let data = Data(count: 586432)
        trial.digest = digest(data)
        for invalid in [data.dropLast(), Data([1]) + data.dropFirst()] {
            XCTAssertThrowsError(try trial.recordRecovery(invalid, since: 5, clock: { 6 })) {
                XCTAssertEqual($0 as? Failure, .mismatch)
            }
        }
        XCTAssertEqual(trial.recoveryMs, 0)
        try trial.recordRecovery(data, since: 5, clock: { 5.125 })
        XCTAssertEqual(trial.recoveryDigest, trial.digest)
        XCTAssertEqual(trial.recoveryMs, 125)
    }

    func test_report_reversedPair_emitsSignedDifferencesAndProvenance() throws {
        var report = Report(mode: "transfer-only")
        for side in ["B", "A"] {
            var row = try Trial(side: side, hostPID: 1, workerPID: nil, before: Snapshot(host: Usage(), worker: nil))
            row.pair = 2
            row.recoveryMs = side == "A" ? 3 : 2
            row.warmMs = side == "A" ? [2, 4] : [5, 1]
            report.trials.append(row)
        }
        try report.finish()
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(report)) as? [String: Any])
        XCTAssertNil(json["modelSHA256"])
        XCTAssertNotNil(json["timestampUTC"])
        XCTAssertNotNil(json["localGit"])
        for key in ["loadBefore", "loadAfter"] {
            XCTAssertEqual((json[key] as? [Double])?.count, 3)
        }
        let pair = try XCTUnwrap((json["pairedBMinusAMs"] as? [[String: Any]])?.first)
        XCTAssertEqual(pair["pair"] as? Int, 2)
        XCTAssertEqual(pair["recovery"] as? Double, -1)
        XCTAssertEqual(pair["warm"] as? [Double], [3, -3])
        report.trials[0].warmMs.removeLast()
        XCTAssertThrowsError(try report.finish())
    }

    func test_contentHash_invalidModelRoots_throwModelFailure() throws {
        let manager = FileManager.default
        let root = manager.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? manager.removeItem(at: root) }
        let ordinary = root.appendingPathComponent("ordinary")
        let file = root.appendingPathComponent("file.mlmodelc")
        let link = root.appendingPathComponent("link.mlmodelc")
        try manager.createDirectory(at: ordinary, withIntermediateDirectories: true)
        try Data().write(to: file)
        try manager.createSymbolicLink(at: link, withDestinationURL: ordinary)

        for url in [ordinary, file, link] {
            XCTAssertThrowsError(try contentHash(url), url.lastPathComponent) { error in
                XCTAssertEqual(error as? Failure, .model, url.lastPathComponent)
            }
        }
    }

    func test_contentHash_movedAndChangedFiles_tracksContent() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let a = root.appendingPathComponent("a.mlmodelc"), b = root.appendingPathComponent("b.mlmodelc")
        try FileManager.default.createDirectory(at: a, withIntermediateDirectories: true)
        try Data(repeating: 1, count: 131073).write(to: a.appendingPathComponent("weights"))
        try FileManager.default.copyItem(at: a, to: b)
        let original = try contentHash(a)
        XCTAssertEqual(original.count, 64)
        XCTAssertEqual(try contentHash(b), original)
        try Data(repeating: 2, count: 131073).write(to: b.appendingPathComponent("weights"))
        XCTAssertNotEqual(try contentHash(b), original)
    }
}
