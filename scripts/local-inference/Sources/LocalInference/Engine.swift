import CoreML
import CryptoKit
import Foundation

let inputBytes = 120000 * 4
let waveform = (0..<120000).map { Float(sin(Double($0) * 0.071) * 0.2) }.withUnsafeBytes { Data($0) }
func digest(_ data: Data) -> String {
    SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
}

struct Usage: Codable {
    let rssBytes: UInt64
    let cpuMs: Double

    init() throws {
        var info = mach_task_basic_info()
        var count = mach_msg_type_number_t(MemoryLayout.size(ofValue: info) / 4)
        let status = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(MACH_TASK_BASIC_INFO), $0, &count)
            }
        }
        var usage = rusage()
        guard status == KERN_SUCCESS, getrusage(RUSAGE_SELF, &usage) == 0 else { throw Failure.process }
        rssBytes = info.resident_size
        cpuMs = Double(usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) * 1000
            + Double(usage.ru_utime.tv_usec + usage.ru_stime.tv_usec) / 1000
    }
}

struct Metrics: Codable {
    let usage: Usage
    let engineMs: [Double]
}

final class Engine {
    let url: URL?
    private var model: MLModel?
    private let inputShape: [NSNumber] = [1, 120000]
    private let outputShape: [NSNumber] = [1, 374, 392]
    var times = [Double]()

    init(_ url: URL?) { self.url = url }

    func load() throws {
        guard let url else { return }
        let configuration = MLModelConfiguration()
        configuration.computeUnits = .cpuOnly
        guard url.pathExtension == "mlmodelc",
              let loaded = try? MLModel(contentsOf: url, configuration: configuration) else { throw Failure.model }
        let description = loaded.modelDescription
        let inputs = description.inputDescriptionsByName, outputs = description.outputDescriptionsByName
        guard inputs.count == 1, outputs.count == 1,
              let x = inputs["waveform"]?.multiArrayConstraint, x.shape == inputShape, x.dataType == .float32,
              let y = outputs["logits"]?.multiArrayConstraint, y.shape == outputShape, y.dataType == .float32
        else { throw Failure.model }
        model = loaded
    }

    func unload() { model = nil }

    func predict(_ data: Data) throws -> Data {
        guard data.count == inputBytes else { throw Failure.frame }
        guard url != nil else { return data + Data(count: limit - inputBytes) }
        guard let model else { throw Failure.model }
        let input = try MLMultiArray(shape: inputShape, dataType: .float32)
        guard input.strides.last == 1, Int(bitPattern: input.dataPointer).isMultiple(of: MemoryLayout<Float>.alignment)
        else { throw Failure.model }
        data.copyBytes(to: input.dataPointer.assumingMemoryBound(to: UInt8.self), count: inputBytes)
        let features = try MLDictionaryFeatureProvider(dictionary: ["waveform": input])
        let start = now()
        let prediction = try model.prediction(from: features)
        times.append(ms(start))
        guard let result = prediction.featureValue(for: "logits")?.multiArrayValue,
              result.shape == outputShape, result.dataType == .float32,
              result.strides.suffix(2) == [392, 1],
              Int(bitPattern: result.dataPointer).isMultiple(of: MemoryLayout<Float>.alignment) else { throw Failure.model }
        return Data(bytes: result.dataPointer, count: limit)
    }

    func perform(_ op: Op, _ data: Data) throws -> Data {
        try autoreleasepool {
            guard op == .predict || data.isEmpty else { throw Failure.frame }
            switch op {
            case .load: try load()
            case .predict: return try predict(data)
            case .unload: unload()
            case .metrics: return try JSONEncoder().encode(Metrics(usage: Usage(), engineMs: times))
            case .quit: break
            default: throw Failure.frame
            }
            return Data()
        }
    }
}

func worker(_ pipe: Channel, _ url: URL?) throws {
    let engine = Engine(url)
    for id: UInt32 in 1...64 {
        do {
            let (op, data) = try pipe.receive(id, until: now() + 30)
            let result = try engine.perform(op, data)
            try pipe.send(op, id, result, until: now() + 10)
            if op == .quit { return }
        } catch {
            try pipe.send(.error, id, Data(((error as? Failure) ?? .model).rawValue.utf8), until: now() + 1)
            return
        }
    }
}
