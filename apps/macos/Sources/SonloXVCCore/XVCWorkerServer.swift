import Foundation

/// Exact Swift state-machine parity with `workers/xvc/worker.py`.
public final class XVCWorker {
    private let adapter: any XVCModelAdapter
    private var epochs: (UInt64, UInt64)?
    private var stepMs: Int?
    private var ready = false
    private var turns: [UInt64: XVCStreamState] = [:]

    public init(adapter: any XVCModelAdapter) {
        self.adapter = adapter
    }

    public func dispatch(_ frame: SXVCFrame) throws -> [SXVCFrame] {
        let frameEpochs = (frame.workerEpoch, frame.sessionEpoch)
        if epochs == nil {
            guard frame.kind == .hello else {
                throw SXVCError.protocolError("expected_hello")
            }
            let cfg = try parseJSON(frame.payload)
            guard (cfg["protocol_version"] as? Int) == Int(SXVCConstants.protocolVersion) else {
                throw SXVCError.protocolError("expected_hello")
            }
            epochs = frameEpochs
            return [try frame.replyJSON(kind: .ready, object: [
                "protocol_version": Int(SXVCConstants.protocolVersion),
                "model_id": "xvc",
                "capabilities": ["streaming_vc"],
            ])]
        }
        guard epochs! == frameEpochs else {
            throw SXVCError.protocolError("stale_epoch")
        }
        if frame.kind == .shutdown {
            for state in turns.values { state.cancel() }
            turns.removeAll()
            return []
        }
        if frame.kind == .loadModel && stepMs == nil {
            let cfg = try parseJSON(frame.payload)
            guard let step = cfg["step_ms"] as? Int,
                  step == 160 || step == 200,
                  (cfg["sample_rate"] as? Int) == 24000,
                  let root = cfg["model_root"] as? String, !root.isEmpty,
                  let version = cfg["model_version"] as? String, !version.isEmpty
            else {
                throw SXVCError.protocolError("invalid_model")
            }
            let device = try adapter.load(root: root, version: version)
            stepMs = step
            return [try frame.replyJSON(kind: .ready, object: [
                "model_version": version,
                "step_ms": step,
                "sample_rate": 24000,
                "device": device,
            ])]
        }
        if frame.kind == .extract, stepMs != nil {
            let (meta, pcm) = try splitMetadata(frame.payload)
            guard (meta["sample_rate"] as? Int) == 24000, pcm.count % 2 == 0 else {
                throw SXVCError.protocolError("invalid_pcm")
            }
            let (blob, score) = try adapter.extractFeatures(pcm24k: pcm)
            guard !blob.isEmpty, (0.0...1.0).contains(score) else {
                throw SXVCError.protocolError("invalid_features")
            }
            let header = try JSONSerialization.data(
                withJSONObject: ["feature_version": 1, "speaker_consistency": score],
                options: [.sortedKeys]
            )
            let total = 4 + header.count + blob.count
            try SXVCFrameKind.features.validatePayloadLength(total)
            var payload = Data(capacity: total)
            var headerLen = UInt32(header.count).littleEndian
            withUnsafeBytes(of: &headerLen) { payload.append(contentsOf: $0) }
            payload.append(header)
            payload.append(blob)
            return [frame.reply(kind: .features, payload: payload)]
        }
        if frame.kind == .loadFeatures, stepMs != nil, !ready {
            let (meta, data) = try splitMetadata(frame.payload)
            guard let version = meta["profile_version"] as? Int,
                  (1...65535).contains(version),
                  let source = meta["source_kind"] as? String,
                  source == "features" || source == "reference_pcm24k",
                  source != "reference_pcm24k" || data.count % 2 == 0
            else {
                throw SXVCError.protocolError("invalid_features")
            }
            try adapter.prepareFeatures(source: source, data: data)
            ready = true
            return [try frame.replyJSON(kind: .ready, object: ["profile_version": version])]
        }
        guard ready, let stepMs else {
            throw SXVCError.protocolError("not_ready")
        }
        let turn = frame.turnGen
        if frame.kind == .warmupStep {
            let state = XVCStreamState(stepMs: stepMs, adapter: adapter)
            defer { state.cancel() }
            var warmup = frame.payload.prefix(11520)
            if warmup.count < 11520 {
                warmup.append(Data(count: 11520 - warmup.count))
            }
            _ = try state.submit(warmup)
            return [frame.reply(kind: .stepDone)]
        }
        if frame.kind == .beginTurn && turns[turn] == nil {
            turns[turn] = XVCStreamState(stepMs: stepMs, adapter: adapter)
            return [frame.reply(kind: .ready)]
        }
        if frame.kind == .cancelTurn {
            if let state = turns.removeValue(forKey: turn) {
                state.cancel()
            }
            return [frame.reply(kind: .cancelled)]
        }
        guard (frame.kind == .step || frame.kind == .drain),
              let state = turns[turn]
        else {
            throw SXVCError.protocolError("invalid_turn")
        }
        let byteLimit = Int(frame.realSamples) * 2
        guard byteLimit <= frame.payload.count else {
            throw SXVCError.protocolError("invalid_samples")
        }
        var pcm = try state.submit(frame.payload.prefix(byteLimit))
        if frame.kind == .drain {
            pcm.append(try state.drain())
            turns.removeValue(forKey: turn)
        }
        var responses: [SXVCFrame] = []
        var offset = 0
        while offset < pcm.count {
            let end = min(pcm.count, offset + SXVCConstants.maxAudioPayload)
            let chunk = pcm.subdata(in: offset..<end)
            responses.append(frame.reply(kind: .audio, payload: chunk, realSamples: UInt32(chunk.count / 2)))
            offset = end
        }
        responses.append(frame.reply(kind: frame.kind == .drain ? .drained : .stepDone))
        return responses
    }

    public static func serve(adapter: any XVCModelAdapter, inputFD: Int32, outputFD: Int32) {
        let worker = XVCWorker(adapter: adapter)
        while true {
            var current = SXVCFrame(kind: .error)
            do {
                guard let frame = try SXVCIO.readFrame(from: inputFD) else { return }
                current = frame
                let responses = try worker.dispatch(frame)
                for response in responses {
                    try SXVCIO.writeFrame(response, to: outputFD)
                }
                if frame.kind == .shutdown { return }
            } catch let error as SXVCError {
                if case .eof = error { return }
                if let errFrame = try? current.replyJSON(
                    kind: .error,
                    object: ["code": error.safeCode, "fatal": true]
                ) {
                    try? SXVCIO.writeFrame(errFrame, to: outputFD)
                }
                return
            } catch {
                if let errFrame = try? current.replyJSON(
                    kind: .error,
                    object: ["code": "model_error", "fatal": true]
                ) {
                    try? SXVCIO.writeFrame(errFrame, to: outputFD)
                }
                return
            }
        }
    }

    private func parseJSON(_ data: Data) throws -> [String: Any] {
        guard let obj = try? JSONSerialization.jsonObject(with: data),
              let dict = obj as? [String: Any]
        else { throw SXVCError.protocolError("invalid_json") }
        return dict
    }

    private func splitMetadata(_ data: Data) throws -> ([String: Any], Data) {
        guard data.count > 4 else { throw SXVCError.protocolError("invalid_metadata") }
        var size: UInt32 = 0
        _ = withUnsafeMutableBytes(of: &size) { data.copyBytes(to: $0, from: 0..<4) }
        let metaLen = Int(UInt32(littleEndian: size))
        guard metaLen > 0, metaLen <= SXVCConstants.maxControlPayload, data.count > 4 + metaLen else {
            throw SXVCError.protocolError("invalid_metadata")
        }
        let meta = try parseJSON(data.subdata(in: 4..<(4 + metaLen)))
        return (meta, data.subdata(in: (4 + metaLen)..<data.count))
    }
}
