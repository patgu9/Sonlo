import Foundation
import Testing
@testable import SonloXVCCore

struct SonloXVCTests {
    /// [TC-MAC-750]
    @Test func sxvcFrame_roundTrip_rejectsBadMagicAndOversizedPayload() throws {
        let frame = SXVCFrame(
            kind: .step,
            workerEpoch: 2,
            sessionEpoch: 3,
            turnGen: 7,
            seq: 9,
            realSamples: 1,
            flags: 1,
            payload: Data([0x10, 0x20])
        )
        let encoded = try frame.encode()
        #expect(encoded.count == 54)
        #expect(Array(encoded.prefix(4)) == Array("SXVC".utf8))
        let decoded = try SXVCFrame.decode(encoded)
        #expect(decoded == frame)

        var badMagic = encoded
        badMagic[0] = 0
        #expect(throws: SXVCError.self) { _ = try SXVCFrame.decode(badMagic) }

        let oddAudio = SXVCFrame(kind: .step, payload: Data([1, 2, 3]))
        #expect(throws: SXVCError.self) { _ = try oddAudio.encode() }
    }

    /// [TC-MAC-751]
    @Test(arguments: [160, 200])
    func streamState_zeroDrift_exactSamplesAcrossShortAndLongTurns(_ stepMs: Int) throws {
        let adapter = XVCIdentityAdapter()
        for sampleCount in [0, 1, 1800, 4320, 5760, 12000, 24000] {
            let state = XVCStreamState(stepMs: stepMs, adapter: adapter)
            var input = [Float](repeating: 0, count: sampleCount)
            for i in 0..<sampleCount {
                input[i] = Float(sin(2.0 * .pi * 440.0 * Double(i) / 24000.0) * 0.25)
            }
            let pcm = packPCM16LE(input)
            var out = Data()
            var offset = 0
            let chunkBytes = 1920 * 2
            while offset < pcm.count {
                let end = min(pcm.count, offset + chunkBytes)
                out.append(try state.submit(pcm.subdata(in: offset..<end)))
                offset = end
            }
            out.append(try state.drain())
            #expect(out.count == pcm.count, "Expected 0 sample drift for \(sampleCount) samples at \(stepMs) ms")
        }
    }

    /// [TC-MAC-752]
    @Test func enrollmentDSP_melFBankAndFeatureBlob_produceFiniteStaticShapes() throws {
        let count = 16000 * 6
        var pcm16k = [Float](repeating: 0, count: count)
        for i in 0..<count {
            pcm16k[i] = Float(sin(2.0 * .pi * 220.0 * Double(i) / 16000.0) * 0.3)
        }
        let mel = XVCEnrollmentDSP.computeSlaneyMel128(pcm16k: pcm16k)
        #expect(mel.count == XVCFeatureBlob.melBins * XVCFeatureBlob.staticMelFrames)
        let melFinite = mel.allSatisfy(\.isFinite)
        #expect(melFinite)

        let (frames, fbank) = XVCEnrollmentDSP.computeKaldiFBank80(pcm16k: pcm16k)
        #expect(frames >= 32 && frames <= 1500)
        #expect(fbank.count == frames * 80)
        let fbankFinite = fbank.allSatisfy(\.isFinite)
        #expect(fbankFinite)

        let spk = (0..<XVCFeatureBlob.speakerDim).map { Float($0) * 0.01 }
        let blob = try XVCFeatureBlob(spkEmb: spk, frameCondition: mel)
        let bytes = blob.serialize()
        let restored = try XVCFeatureBlob.deserialize(bytes)
        #expect(restored == blob)

        let pcm24k = packPCM16LE((0..<48000).map { Float(sin(2.0 * .pi * 300.0 * Double($0) / 24000.0) * 0.2) })
        let consistency = XVCSpeakerQuality.speakerConsistency(pcm24k: pcm24k)
        #expect(consistency > 0.9 && consistency <= 1.0)
    }

    /// [TC-MAC-753]
    @Test func workerStateMachine_identityHandshakeExtractAndTurn_succeedsWithZeroDrift() throws {
        let worker = XVCWorker(adapter: XVCIdentityAdapter())
        let hello = try SXVCFrame(kind: .hello, seq: 1).replyJSON(kind: .hello, object: ["protocol_version": 1])
        let helloReplies = try worker.dispatch(hello)
        #expect(helloReplies.count == 1 && helloReplies[0].kind == .ready)

        let loadModel = try SXVCFrame(kind: .loadModel, seq: 2).replyJSON(kind: .loadModel, object: [
            "model_root": "/tmp",
            "model_version": "v1",
            "step_ms": 160,
            "sample_rate": 24000,
        ])
        let loadReplies = try worker.dispatch(loadModel)
        #expect(loadReplies.count == 1 && loadReplies[0].kind == .ready)

        let pcm24k = packPCM16LE((0..<24000).map { Float(sin(2.0 * .pi * 330.0 * Double($0) / 24000.0) * 0.2) })
        let meta = Data(#"{"sample_rate":24000}"#.utf8)
        var extractPayload = Data()
        var metaLen = UInt32(meta.count).littleEndian
        withUnsafeBytes(of: &metaLen) { extractPayload.append(contentsOf: $0) }
        extractPayload.append(meta)
        extractPayload.append(pcm24k)
        let extractReplies = try worker.dispatch(SXVCFrame(kind: .extract, seq: 3, payload: extractPayload))
        #expect(extractReplies.count == 1 && extractReplies[0].kind == .features)

        let featMeta = Data(#"{"profile_version":1,"source_kind":"reference_pcm24k"}"#.utf8)
        var loadFeatPayload = Data()
        var featMetaLen = UInt32(featMeta.count).littleEndian
        withUnsafeBytes(of: &featMetaLen) { loadFeatPayload.append(contentsOf: $0) }
        loadFeatPayload.append(featMeta)
        loadFeatPayload.append(pcm24k)
        let featReplies = try worker.dispatch(SXVCFrame(kind: .loadFeatures, seq: 4, payload: loadFeatPayload))
        #expect(featReplies.count == 1 && featReplies[0].kind == .ready)

        let warmupReplies = try worker.dispatch(SXVCFrame(kind: .warmupStep, seq: 5, payload: Data(count: 11520)))
        #expect(warmupReplies.count == 1 && warmupReplies[0].kind == .stepDone)

        _ = try worker.dispatch(SXVCFrame(kind: .beginTurn, turnGen: 1, seq: 6))
        let shortPcm = packPCM16LE((0..<4320).map { Float(sin(2.0 * .pi * 440.0 * Double($0) / 24000.0) * 0.2) })
        let stepReplies = try worker.dispatch(SXVCFrame(kind: .step, turnGen: 1, seq: 7, realSamples: 4320, payload: shortPcm))
        let drainReplies = try worker.dispatch(SXVCFrame(kind: .drain, turnGen: 1, seq: 8, realSamples: 0, payload: Data()))
        let audioBytes = (stepReplies + drainReplies)
            .filter { $0.kind == .audio }
            .reduce(0) { $0 + $1.payload.count }
        #expect(audioBytes == shortPcm.count)
        #expect(drainReplies.last?.kind == .drained)
    }

    /// [TC-MAC-754] Causal polyphase resampler produces exact chunk lengths, unity DC gain, and high sine round-trip SNR.
    @Test func resampler_firstWindowAndSineRoundtrip_exactCountsAndHighSNR() {
        let down = XVCResampler(sourceRate: 24000, targetRate: 16000)
        let first5760 = [Float](repeating: 1.0, count: 5760)
        let firstOut = down.process(first5760)
        #expect(firstOut.count == 3840)

        let next3840 = [Float](repeating: 1.0, count: 3840)
        let nextOut = down.process(next3840)
        #expect(nextOut.count == 2560)
        // Steady-state DC response must equal 1.0 across all polyphase sub-filters
        let dcError = nextOut.map { abs($0 - 1.0) }.max() ?? 1.0
        #expect(dcError < 1e-5)

        let up = XVCResampler(sourceRate: 16000, targetRate: 24000)
        let upChunk = up.process(nextOut)
        #expect(upChunk.count == 3840)

        // Full 24k -> 16k -> 24k sine wave round-trip SNR check (verifies zero polyphase tap truncation)
        let n = 12_000
        let input = (0..<n).map { i -> Float in
            let t = Double(i) / 24000.0
            return Float(0.4 * sin(2.0 * .pi * 440.0 * t) + 0.3 * sin(2.0 * .pi * 1000.0 * t))
        }
        let d = XVCResampler(sourceRate: 24000, targetRate: 16000)
        let u = XVCResampler(sourceRate: 16000, targetRate: 24000)
        let mid = d.process(input, last: true)
        #expect(mid.count == 8000)
        let back = u.process(mid, last: true)
        #expect(back.count == n)

        // Measure SNR in steady interior aligned to the known linear causal FIR delay
        var bestSNR = -Double.infinity
        for lag in 0...80 {
            var sig = 0.0
            var err = 0.0
            for i in 1000..<(n - 1000) {
                let r = Double(input[i])
                let y = Double(back[i + lag])
                sig += r * r
                err += (r - y) * (r - y)
            }
            let snr = 10.0 * log10(sig / max(err, 1e-12))
            if snr > bestSNR { bestSNR = snr }
        }
        #expect(bestSNR > 45.0)
    }

    /// [TC-MAC-755] XVCFeatureBlob decodes variable-frame XVCF and legacy uncompressed PyTorch torch.save ZIP blobs.
    @Test func featureBlob_decodesVariableFrameXVCFAndLegacyPyTorchZip() throws {
        // 1. Variable-frame XVCF (e.g. 100 frames written by Python native worker) fits cleanly to 253 frames
        let spk = (0..<XVCFeatureBlob.speakerDim).map { Float($0) * 0.01 }
        let frames = 100
        var rawMel = [Float](repeating: 0, count: XVCFeatureBlob.melBins * frames)
        for m in 0..<XVCFeatureBlob.melBins {
            for t in 0..<frames {
                rawMel[m * frames + t] = Float(m) * 0.1 + Float(t) * 0.001
            }
        }
        var xvcf = Data(XVCFeatureBlob.magic)
        var ver = UInt16(1).littleEndian
        var res = UInt16(0).littleEndian
        var spkCnt = UInt32(XVCFeatureBlob.speakerDim).littleEndian
        var frmCnt = UInt32(frames).littleEndian
        withUnsafeBytes(of: &ver) { xvcf.append(contentsOf: $0) }
        withUnsafeBytes(of: &res) { xvcf.append(contentsOf: $0) }
        withUnsafeBytes(of: &spkCnt) { xvcf.append(contentsOf: $0) }
        withUnsafeBytes(of: &frmCnt) { xvcf.append(contentsOf: $0) }
        for v in spk {
            var bits = v.bitPattern.littleEndian
            withUnsafeBytes(of: &bits) { xvcf.append(contentsOf: $0) }
        }
        for v in rawMel {
            var bits = v.bitPattern.littleEndian
            withUnsafeBytes(of: &bits) { xvcf.append(contentsOf: $0) }
        }
        let decodedXVCF = try XVCFeatureBlob.deserialize(xvcf)
        #expect(decodedXVCF.spkEmb == spk)
        #expect(decodedXVCF.frameCondition.count == XVCFeatureBlob.melBins * XVCFeatureBlob.staticMelFrames)
        #expect(decodedXVCF.frameCondition[0] == rawMel[0])
        #expect(decodedXVCF.frameCondition[frames] == rawMel[0])

        // 2. Real untouched PyTorch 2.x `torch.save((spk, mel), buf)` binary fixture using ZIP data descriptors
        //    (flags=0x0808, local header compSize=0, uncompSize=0, real sizes in Central Directory + EOCD).
        let pytorchB64 =
            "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"
        let legacyZip = try #require(Data(base64Encoded: pytorchB64))
        // Confirm fixture genuinely uses ZIP data-descriptor flag (bit 3) with zero local sizes
        #expect(legacyZip[6] & 0x08 != 0)
        #expect(legacyZip[18] == 0 && legacyZip[19] == 0 && legacyZip[20] == 0 && legacyZip[21] == 0)

        let decodedZip = try XVCFeatureBlob.deserialize(legacyZip)
        #expect(decodedZip.spkEmb.count == XVCFeatureBlob.speakerDim)
        #expect(abs(decodedZip.spkEmb[0] - 0.0) < 1e-6)
        #expect(abs(decodedZip.spkEmb[191] - 1.91) < 1e-5)
        #expect(decodedZip.frameCondition.count == XVCFeatureBlob.melBins * XVCFeatureBlob.staticMelFrames)
        #expect(abs(decodedZip.frameCondition[0] - 0.0) < 1e-6)
        #expect(abs(decodedZip.frameCondition[1] - 0.001) < 1e-6)
        #expect(abs(decodedZip.frameCondition[2] - 0.0) < 1e-6)
    }
}
