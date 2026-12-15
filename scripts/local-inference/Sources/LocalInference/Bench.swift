import Foundation

struct Stats: Codable {
    let n: Int
    let min, p50, p95, p99, max: Double

    init(_ samples: [Double]) {
        let sorted = samples.sorted()
        n = samples.count
        func rank(_ percent: Int) -> Double { sorted[(samples.count * percent + 99) / 100 - 1] }
        min = sorted[0]
        p50 = rank(50)
        p95 = rank(95)
        p99 = rank(99)
        max = sorted[samples.count - 1]
    }
}

func order(_ pair: Int) -> [String] { pair.isMultiple(of: 2) ? ["B", "A"] : ["A", "B"] }

struct Snapshot: Codable {
    let host: Usage
    let worker: Usage?
}

struct Trial: Codable {
    let side: String
    let hostPID: pid_t
    let workerPID: pid_t?
    let before: Snapshot
    var loaded, beforeSampling, afterSampling, beforeIdle, afterIdle, beforeUnload, released: Snapshot?
    var pair = 0
    var launchToFirstMs = 0.0, loadMs = 0.0, firstMs = 0.0, reloadMs = 0.0, recoveryMs = 0.0
    var warmupMs = [Double](), warmMs = [Double](), engineMs = [Double]()
    var digest = "", recoveryDigest = ""
    var reaped = false
    var hostSurvived = false
    var restartedPID: pid_t?
}

struct Config {
    let executable: URL
    let args: [String]
    let url: URL?

    init(_ args: [String]) throws {
        self.args = args
        executable = URL(fileURLWithPath: CommandLine.arguments[0]).standardizedFileURL
        if args == ["--transport-only"] { url = nil }
        else if args.count == 2 && args[0] == "--model" && !args[1].isEmpty {
            url = URL(fileURLWithPath: args[1])
        } else { throw Failure.usage }
    }
}

func host(_ pipe: Channel, _ config: Config, _ side: String, restart: Bool, event: inout UInt32) throws {
    let engine = Engine(config.url)
    func spawn() throws -> Peer { try Peer(config.executable, ["worker"] + config.args) }
    var peer: Peer?

    @discardableResult
    func call(_ op: Op, _ body: Data = Data()) throws -> Data {
        if let peer { return try peer.request(body, op: op) }
        return try engine.perform(op, body)
    }
    func metrics() throws -> Metrics { try JSONDecoder().decode(Metrics.self, from: call(.metrics)) }
    func snapshot() throws -> Snapshot {
        try Snapshot(host: Usage(), worker: peer == nil ? nil : metrics().usage)
    }
    func recover() throws {
        let (op, input) = try pipe.receive(event, until: now() + 20)
        guard op == .predict else { throw Failure.frame }
        if side == "B" { peer = try spawn() }
        try call(.load)
        let output = try call(.predict, input)
        try pipe.send(.predict, event, output, until: now() + 10)
        event += 1
        var pid = (peer?.pid ?? getpid()).bigEndian
        try pipe.send(.restarted, event, withUnsafeBytes(of: &pid) { Data($0) }, until: now() + 5)
        try call(.quit)
        try peer?.stop()
    }
    if restart { return try recover() }
    let data = waveform
    if side == "B" { peer = try spawn() }
    var trial = try Trial(side: side, hostPID: getpid(), workerPID: peer?.pid, before: snapshot())
    func predict() throws -> Double {
        let start = now()
        let result = try call(.predict, data)
        let duration = ms(start)
        let hash = try validatedDigest(result)
        guard trial.digest.isEmpty || hash == trial.digest else { throw Failure.mismatch }
        trial.digest = hash
        return duration
    }

    let loadStart = now()
    try call(.load)
    trial.loadMs = ms(loadStart)
    trial.firstMs = try predict()
    try pipe.send(.first, 1, Data(trial.digest.utf8), until: now() + 5)
    event = 2
    trial.loaded = try snapshot()
    for _ in 0..<2 { trial.warmupMs.append(try predict()) }
    trial.beforeSampling = try snapshot()
    for _ in 0..<10 { trial.warmMs.append(try predict()) }
    trial.afterSampling = try snapshot()
    trial.engineMs = try metrics().engineMs
    guard trial.engineMs.count == (config.url == nil ? 0 : 13) else { throw Failure.model }
    trial.beforeIdle = try snapshot()
    Thread.sleep(forTimeInterval: 1)
    trial.afterIdle = try snapshot()
    trial.beforeUnload = trial.afterIdle
    try call(.unload)
    trial.released = try snapshot()
    let reload = now()
    try call(.load)
    _ = try predict()
    trial.reloadMs = ms(reload)
    if let old = peer {
        try old.crash()
        trial.reaped = true
        peer = nil
    }
    try pipe.send(.report, 2, JSONEncoder().encode(trial), until: now() + 5)
    event = 3
    if side == "B" { try recover() }
    else { _ = try pipe.receive(event, until: now() + 10); throw Failure.frame }
}

func validatedDigest(_ data: Data) throws -> String {
    guard data.count == limit, data.withUnsafeBytes({ bytes in
        stride(from: 0, to: bytes.count, by: 4).allSatisfy {
            bytes.loadUnaligned(fromByteOffset: $0, as: Float.self).isFinite
        }
    }) else { throw Failure.mismatch }
    return digest(data)
}

struct Report: Encodable {
    let mode: String
    let timestampUTC = ISO8601DateFormatter().string(from: Date())
    var localGit = GitSource()
    var modelSHA256, executableSHA256: String?
    var loadBefore = systemLoad(), loadAfter = [Double]()
    var pairedBMinusAMs = [Difference]()
    let os = ProcessInfo.processInfo.operatingSystemVersionString
    let logicalCPUs = ProcessInfo.processInfo.processorCount
    let inputSHA256 = digest(waveform)
    let requestBytes = inputBytes, resultBytes = limit
    let idleSeconds = 1
    let errors = [String]()
    var trials = [Trial]()
    var summaryMs = [String: [String: Stats]]()
}

func bench(_ config: Config) throws -> Report {
    var report = Report(mode: config.url == nil ? "transfer-only" : "coreml-cpuOnly")
    report.localGit = localSource()
    report.executableSHA256 = try? fileHash(config.executable)
    report.modelSHA256 = try config.url.map(contentHash)
    report.loadBefore = systemLoad()
    for pair in 1...6 {
        for side in order(pair) {
            let start = now()
            let host = try Peer(config.executable, [side] + config.args)
            let first = try host.request(op: .first, receiveOnly: true)
            let launch = ms(start)
            let bytes = try host.request(seconds: 90, op: .report, receiveOnly: true)
            var trial = try JSONDecoder().decode(Trial.self, from: bytes)
            guard trial.side == side, trial.hostPID == host.pid, first == Data(trial.digest.utf8),
                  trial.digest == (report.trials.first?.digest ?? trial.digest) else { throw Failure.mismatch }
            trial.launchToFirstMs = launch
            trial.pair = pair
            if side == "A" {
                try host.crash()
                trial.reaped = true
            }
            guard trial.reaped else { throw Failure.process }
            let recovery = now()
            let route = side == "A" ? try Peer(config.executable, ["restart"] + config.args) : host
            let result = try route.request(waveform)
            try trial.recordRecovery(result, since: recovery)
            let identifier = try route.request(op: .restarted, receiveOnly: true)
            let pid = identifier.withUnsafeBytes { $0.loadUnaligned(as: pid_t.self).bigEndian }
            guard pid > 1, side == "A" ? pid == route.pid : pid != host.pid else { throw Failure.process }
            trial.restartedPID = pid
            trial.hostSurvived = route.pid == trial.hostPID
            try route.stop()
            guard trial.reaped, trial.hostSurvived == (side == "B"), trial.recoveryDigest == trial.digest,
                  trial.restartedPID != (trial.workerPID ?? trial.hostPID) else { throw Failure.mismatch }
            report.trials.append(trial)
        }
    }
    try report.finish()
    for side in ["A", "B"] {
        let rows = report.trials.filter { $0.side == side }
        var values = ["warm": Stats(rows.flatMap(\.warmMs)), "launchToFirst": Stats(rows.map(\.launchToFirstMs)),
                      "load": Stats(rows.map(\.loadMs)), "first": Stats(rows.map(\.firstMs)),
                      "reload": Stats(rows.map(\.reloadMs)), "recovery": Stats(rows.map(\.recoveryMs))]
        if config.url != nil { values["warmEngine"] = Stats(rows.flatMap { $0.engineMs.suffix(10) }) }
        report.summaryMs[side] = values
    }
    return report
}

extension Trial {
    mutating func recordRecovery(_ result: Data, since start: Double, clock: () -> Double = now) throws {
        let hash = try validatedDigest(result)
        guard hash == digest else { throw Failure.mismatch }
        recoveryMs = (clock() - start) * 1000
        recoveryDigest = hash
    }
}

struct Difference: Encodable {
    let pair: Int
    let launchToFirst, load, first, reload, recovery: Double
    let warmup, warm, engine: [Double]
}

extension Report {
    mutating func finish() throws {
        loadAfter = systemLoad()
        let pairs = Dictionary(grouping: trials, by: { $0.pair })
        pairedBMinusAMs = try pairs.keys.sorted().map { number in
            guard let rows = pairs[number], rows.count == 2,
                  let a = rows.first(where: { $0.side == "A" }), let b = rows.first(where: { $0.side == "B" }),
                  a.warmMs.count == b.warmMs.count, a.warmupMs.count == b.warmupMs.count,
                  a.engineMs.count == b.engineMs.count else { throw Failure.mismatch }
            return Difference(pair: number, launchToFirst: b.launchToFirstMs - a.launchToFirstMs,
                              load: b.loadMs - a.loadMs, first: b.firstMs - a.firstMs,
                              reload: b.reloadMs - a.reloadMs, recovery: b.recoveryMs - a.recoveryMs,
                              warmup: zip(b.warmupMs, a.warmupMs).map(-), warm: zip(b.warmMs, a.warmMs).map(-),
                              engine: zip(b.engineMs, a.engineMs).map(-))
        }
    }
}
