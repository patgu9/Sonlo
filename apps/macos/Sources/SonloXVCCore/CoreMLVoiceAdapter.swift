import CoreML
import CryptoKit
import Foundation

public protocol XVCModelAdapter: AnyObject {
    func load(root: String, version: String) throws -> String
    func extractFeatures(pcm24k: Data) throws -> (blob: Data, speakerConsistency: Double)
    func prepareFeatures(source: String, data: Data) throws
    func beginTurn()
    func step(window: [Float]) throws -> [Float]
    func drain() -> [Float]
    func cancelTurn()
}

public extension XVCModelAdapter {
    func beginTurn() {}
    func drain() -> [Float] { [] }
    func cancelTurn() {}
}

public final class XVCIdentityAdapter: XVCModelAdapter {
    public init() {}

    public func load(root: String, version: String) throws -> String { "cpu" }

    public func extractFeatures(pcm24k: Data) throws -> (blob: Data, speakerConsistency: Double) {
        let digest = Data(SHA256.hash(data: pcm24k))
        return (digest, XVCSpeakerQuality.speakerConsistency(pcm24k: pcm24k))
    }

    public func prepareFeatures(source: String, data: Data) throws {}

    public func step(window: [Float]) throws -> [Float] { window }
}

public struct XVCCoreMLModelSpec: Equatable, Sendable {
    public let acousticRelPath: String
    public let mainRelPath: String
    public let speakerRelPath: String

    public init(
        acousticRelPath: String = "xvc_acoustic_fp32.mlmodelc",
        mainRelPath: String = "xvc_main_fp16.mlmodelc",
        speakerRelPath: String = "xvc_eres2net_fp16.mlmodelc"
    ) {
        self.acousticRelPath = acousticRelPath
        self.mainRelPath = mainRelPath
        self.speakerRelPath = speakerRelPath
    }
}

/// 2-stage hybrid-precision Core ML X-VC engine:
/// - Stage 1 (`xvc_acoustic_fp32.mlmodelc`): `.cpuAndGPU` (FP32)
/// - Stage 2 (`xvc_main_fp16.mlmodelc`): `.cpuAndGPU` (FP16)
/// - Speaker Enrollment (`xvc_eres2net_fp16.mlmodelc`): `.cpuAndNeuralEngine` (FP16)
public final class XVCCoreMLAdapter: XVCModelAdapter {
    private let spec: XVCCoreMLModelSpec
    private var acousticModel: MLModel?
    private var mainModel: MLModel?
    private var speakerModel: MLModel?

    private var wavArray: MLMultiArray?
    private var spkArray: MLMultiArray?
    private var melArray: MLMultiArray?

    public init(spec: XVCCoreMLModelSpec = XVCCoreMLModelSpec()) {
        self.spec = spec
    }

    public func load(root: String, version: String) throws -> String {
        let baseURL = URL(fileURLWithPath: root, isDirectory: true)
        let acousticURL = baseURL.appendingPathComponent(spec.acousticRelPath, isDirectory: true)
        let mainURL = baseURL.appendingPathComponent(spec.mainRelPath, isDirectory: true)
        let speakerURL = baseURL.appendingPathComponent(spec.speakerRelPath, isDirectory: true)

        let gpuConfig = MLModelConfiguration()
        gpuConfig.computeUnits = .cpuAndGPU
        let aneConfig = MLModelConfiguration()
        aneConfig.computeUnits = .cpuAndNeuralEngine

        acousticModel = try MLModel(contentsOf: acousticURL, configuration: gpuConfig)
        mainModel = try MLModel(contentsOf: mainURL, configuration: gpuConfig)
        speakerModel = try MLModel(contentsOf: speakerURL, configuration: aneConfig)

        wavArray = try MLMultiArray(shape: [1, 1, NSNumber(value: XVCDSPConstants.totalWindowSamples)], dataType: .float32)
        spkArray = try MLMultiArray(shape: [1, NSNumber(value: XVCFeatureBlob.speakerDim)], dataType: .float32)
        melArray = try MLMultiArray(
            shape: [1, NSNumber(value: XVCFeatureBlob.melBins), NSNumber(value: XVCFeatureBlob.staticMelFrames)],
            dataType: .float32
        )
        return "coreml-gpu-hybrid"
    }

    public func extractFeatures(pcm24k: Data) throws -> (blob: Data, speakerConsistency: Double) {
        let features = try precompute(pcm24k: pcm24k)
        let consistency = XVCSpeakerQuality.speakerConsistency(pcm24k: pcm24k)
        return (features.serialize(), consistency)
    }

    public func prepareFeatures(source: String, data: Data) throws {
        let blob: XVCFeatureBlob
        if source == "features" {
            blob = try XVCFeatureBlob.deserialize(data)
        } else {
            blob = try precompute(pcm24k: data)
        }
        guard let spkArray, let melArray else {
            throw SXVCError.modelError("model_not_loaded")
        }
        Self.writeFloat32(blob.spkEmb, to: spkArray)
        Self.writeFloat32(blob.frameCondition, to: melArray)
    }

    public func step(window: [Float]) throws -> [Float] {
        guard let acousticModel, let mainModel,
              let wavArray, let spkArray, let melArray
        else { throw SXVCError.modelError("model_not_loaded") }
        guard window.count == XVCDSPConstants.totalWindowSamples else {
            throw SXVCError.sampleCountMismatch
        }

        Self.writeFloat32(window, to: wavArray)

        let stage1Input = try MLDictionaryFeatureProvider(dictionary: [
            "source_wav": MLFeatureValue(multiArray: wavArray),
        ])
        let stage1Out = try acousticModel.prediction(from: stage1Input)
        guard let acousticQuantized = stage1Out.featureValue(for: "acoustic_quantized")?.multiArrayValue else {
            throw SXVCError.modelError("missing_acoustic_quantized")
        }

        let stage2Input = try MLDictionaryFeatureProvider(dictionary: [
            "source_wav": MLFeatureValue(multiArray: wavArray),
            "acoustic_quantized": MLFeatureValue(multiArray: acousticQuantized),
            "spk_emb": MLFeatureValue(multiArray: spkArray),
            "frame_condition": MLFeatureValue(multiArray: melArray),
        ])
        let stage2Out = try mainModel.prediction(from: stage2Input)
        guard let converted = stage2Out.featureValue(for: "converted_wav")?.multiArrayValue else {
            throw SXVCError.modelError("missing_converted_wav")
        }
        return Self.readFloats(from: converted, expectedCount: XVCDSPConstants.totalWindowSamples)
    }

    private func precompute(pcm24k: Data) throws -> XVCFeatureBlob {
        guard let speakerModel else { throw SXVCError.modelError("model_not_loaded") }
        let resampler = XVCResampler(sourceRate: 24000, targetRate: 16000)
        var ref16k = resampler.process(unpackPCM16LE(pcm24k), last: true)
        let rem = ref16k.count % 1280
        if rem != 0 {
            ref16k.append(contentsOf: repeatElement(0.0, count: 1280 - rem))
        }
        let mel128 = XVCEnrollmentDSP.computeSlaneyMel128(pcm16k: ref16k)
        let (frames, fbankData) = XVCEnrollmentDSP.computeKaldiFBank80(pcm16k: ref16k)
        let fbankArray = try MLMultiArray(shape: [1, NSNumber(value: frames), 80], dataType: .float32)
        Self.writeFloat32(fbankData, to: fbankArray)

        let spkOut = try speakerModel.prediction(from: MLDictionaryFeatureProvider(dictionary: [
            "fbank": MLFeatureValue(multiArray: fbankArray),
        ]))
        let outputName = spkOut.featureNames.contains("spk_emb")
            ? "spk_emb"
            : (spkOut.featureNames.sorted().first ?? "spk_emb")
        guard let spkMulti = spkOut.featureValue(for: outputName)?.multiArrayValue else {
            throw SXVCError.modelError("missing_spk_emb")
        }
        let spkEmb = Self.readFloats(from: spkMulti, expectedCount: XVCFeatureBlob.speakerDim)
        return try XVCFeatureBlob(spkEmb: spkEmb, frameCondition: mel128)
    }

    private static func writeFloat32(_ source: [Float], to array: MLMultiArray) {
        let ptr = array.dataPointer.assumingMemoryBound(to: Float.self)
        source.withUnsafeBufferPointer { buf in
            guard let base = buf.baseAddress else { return }
            ptr.update(from: base, count: min(source.count, array.count))
        }
    }

    private static func readFloats(from array: MLMultiArray, expectedCount: Int) -> [Float] {
        let count = min(expectedCount, array.count)
        var out = [Float](repeating: 0, count: count)
        switch array.dataType {
        case .float32:
            let ptr = array.dataPointer.assumingMemoryBound(to: Float.self)
            for i in 0..<count { out[i] = ptr[i] }
        case .float16:
            let ptr = array.dataPointer.assumingMemoryBound(to: Float16.self)
            for i in 0..<count { out[i] = Float(ptr[i]) }
        case .double:
            let ptr = array.dataPointer.assumingMemoryBound(to: Double.self)
            for i in 0..<count { out[i] = Float(ptr[i]) }
        default:
            for i in 0..<count { out[i] = array[i].floatValue }
        }
        return out
    }
}
