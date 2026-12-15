import CryptoKit
import Foundation

func systemLoad() -> [Double] {
    var values = [Double](repeating: 0, count: 3)
    return getloadavg(&values, 3) == 3 ? values : []
}

private func stream(_ url: URL, into hash: inout SHA256) throws {
    let file = try FileHandle(forReadingFrom: url)
    defer { try? file.close() }
    while let chunk = try file.read(upToCount: 65536), !chunk.isEmpty {
        hash.update(data: chunk)
    }
}

func fileHash(_ url: URL) throws -> String {
    var hash = SHA256()
    try stream(url, into: &hash)
    return hash.finalize().map { String(format: "%02x", $0) }.joined()
}

func contentHash(_ directory: URL) throws -> String {
    guard directory.pathExtension == "mlmodelc",
          let attributes = try? FileManager.default.attributesOfItem(atPath: directory.path),
          attributes[.type] as? FileAttributeType == .typeDirectory else { throw Failure.model }
    var hash = SHA256()
    func visit(_ folder: URL, prefix: String) throws {
        let entries = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
        for url in entries.sorted(by: { $0.lastPathComponent.utf8.lexicographicallyPrecedes($1.lastPathComponent.utf8) }) {
            let info = try url.resourceValues(forKeys: [.isDirectoryKey, .isRegularFileKey, .isSymbolicLinkKey])
            guard info.isSymbolicLink != true else { throw Failure.model }
            let name = prefix + url.lastPathComponent
            if info.isDirectory == true {
                try visit(url, prefix: name + "/")
            } else {
                guard info.isRegularFile == true else { throw Failure.model }
                hash.update(data: Data(name.utf8) + [0])
                hash.update(data: Data(try fileHash(url).utf8))
            }
        }
    }
    do { try visit(directory, prefix: "") } catch { throw Failure.model }
    return hash.finalize().map { String(format: "%02x", $0) }.joined()
}

struct GitSource: Encodable {
    var revision = "unknown"
    var state = "unknown"
}

func localSource() -> GitSource {
    let task = Process()
    task.executableURL = URL(fileURLWithPath: "/usr/bin/git")
    task.currentDirectoryURL = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    task.arguments = ["--no-optional-locks", "status", "--porcelain=v2", "--branch", "--no-ahead-behind",
                      "--ignore-submodules=all", "--untracked-files=normal"]
    guard let data = try? capture(task, seconds: 5) else { return GitSource() }
    let lines = String(decoding: data, as: UTF8.self).split(separator: "\n")
    let prefix = "# branch.oid "
    guard let line = lines.first, line.hasPrefix(prefix) else { return GitSource() }
    let revision = line.dropFirst(prefix.count)
    guard [40, 64].contains(revision.count), revision.allSatisfy(\.isHexDigit) else { return GitSource() }
    return GitSource(revision: String(revision), state: lines.contains { !$0.hasPrefix("# ") } ? "dirty" : "clean")
}
