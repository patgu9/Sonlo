import Foundation

let role = CommandLine.arguments.dropFirst().first ?? "bench"
var monitor: DispatchSourceProcess?
do {
    let config = try Config(Array(CommandLine.arguments.dropFirst(2)))
    if role == "bench" {
        let report = try bench(config)
        print(String(decoding: try JSONEncoder().encode(report), as: UTF8.self))
    } else {
        let parent = getppid()
        guard parent > 1 else { throw Failure.process }
        monitor = DispatchSource.makeProcessSource(identifier: parent, eventMask: .exit, queue: .global())
        monitor?.setEventHandler { _exit(1) }
        monitor?.resume()
        guard getppid() == parent else { throw Failure.process }
        let pipe = try Channel(STDIN_FILENO, STDOUT_FILENO)
        switch role {
        case "worker": try worker(pipe, config.url)
        case "A", "B", "restart":
            var event: UInt32 = 1
            do {
                try host(pipe, config, role == "B" ? "B" : "A", restart: role == "restart", event: &event)
            } catch {
                let failure = (error as? Failure) ?? .model
                try pipe.send(.error, event, Data(failure.rawValue.utf8), until: now() + 1)
                exit(1)
            }
        default: throw Failure.usage
        }
    }
} catch {
    let failure = (error as? Failure) ?? .model
    if role == "bench" { print("{\"errors\":[\"\(failure.rawValue)\"]}") }
    exit(1)
}
