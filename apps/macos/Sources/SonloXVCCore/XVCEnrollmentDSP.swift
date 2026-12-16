import Accelerate
import Foundation

public struct XVCFeatureBlob: Equatable, Sendable {
    public static let magic: [UInt8] = Array("XVCF".utf8)
    public static let version: UInt16 = 1
    public static let speakerDim = 192
    public static let melBins = 128
    public static let staticMelFrames = 253

    public let spkEmb: [Float]
    public let frameCondition: [Float] // [128 * 253] row-major (melBin * 253 + frame)

    public init(spkEmb: [Float], frameCondition: [Float]) throws {
        guard spkEmb.count == Self.speakerDim,
              frameCondition.count == Self.melBins * Self.staticMelFrames,
              spkEmb.allSatisfy(\.isFinite),
              frameCondition.allSatisfy(\.isFinite)
        else { throw SXVCError.protocolError("invalid_features") }
        self.spkEmb = spkEmb
        self.frameCondition = frameCondition
    }

    public func serialize() -> Data {
        let headerBytes = 16
        let spkBytes = spkEmb.count * 4
        let melBytes = frameCondition.count * 4
        var data = Data(capacity: headerBytes + spkBytes + melBytes)
        data.append(contentsOf: Self.magic)
        var ver = Self.version.littleEndian
        var reserved: UInt16 = 0
        var spkCount = UInt32(spkEmb.count).littleEndian
        var frames = UInt32(Self.staticMelFrames).littleEndian
        withUnsafeBytes(of: &ver) { data.append(contentsOf: $0) }
        withUnsafeBytes(of: &reserved) { data.append(contentsOf: $0) }
        withUnsafeBytes(of: &spkCount) { data.append(contentsOf: $0) }
        withUnsafeBytes(of: &frames) { data.append(contentsOf: $0) }
        for v in spkEmb {
            var bits = v.bitPattern.littleEndian
            withUnsafeBytes(of: &bits) { data.append(contentsOf: $0) }
        }
        for v in frameCondition {
            var bits = v.bitPattern.littleEndian
            withUnsafeBytes(of: &bits) { data.append(contentsOf: $0) }
        }
        return data
    }

    public static func deserialize(_ data: Data) throws -> XVCFeatureBlob {
        if data.count >= 4 && Array(data.prefix(4)) == Self.magic {
            return try deserializeXVCF(data)
        }
        // Backward-compatibility: decode legacy Phase 1 PyTorch `torch.save((spk, mel))` ZIP blobs
        // strictly by reading uncompressed raw float32 tensor storage entries (zero pickle execution).
        if data.count >= 30 && Array(data.prefix(4)) == [0x50, 0x4B, 0x03, 0x04] {
            return try deserializeLegacyPyTorchZip(data)
        }
        throw SXVCError.protocolError("invalid_features")
    }

    private static func deserializeXVCF(_ data: Data) throws -> XVCFeatureBlob {
        guard data.count >= 16 else { throw SXVCError.protocolError("invalid_features") }
        let version = readU16(data, at: 4)
        let spkCount = Int(readU32(data, at: 8))
        let melFrames = Int(readU32(data, at: 12))
        guard version == Self.version,
              spkCount == Self.speakerDim,
              melFrames >= 1,
              melFrames <= 4096
        else { throw SXVCError.protocolError("invalid_features") }
        let expected = 16 + (speakerDim + melBins * melFrames) * 4
        guard data.count == expected else { throw SXVCError.protocolError("invalid_features") }
        let spk = readFloat32Array(data, offset: 16, count: speakerDim)
        let rawMel = readFloat32Array(data, offset: 16 + speakerDim * 4, count: melBins * melFrames)
        let mel = fitFrameCondition(rawMel, sourceFrames: melFrames)
        return try XVCFeatureBlob(spkEmb: spk, frameCondition: mel)
    }

    private static func deserializeLegacyPyTorchZip(_ data: Data) throws -> XVCFeatureBlob {
        // Parse the ZIP End of Central Directory (EOCD) and Central Directory entries so
        // real PyTorch `torch.save` archives with data descriptors (`flags & 0x0008`, local
        // header sizes == 0) decode accurately without executing pickle.
        guard data.count >= 22 else { throw SXVCError.protocolError("invalid_features") }
        let minEOCD = max(0, data.count - 65_557)
        var eocdOffset: Int?
        var scan = data.count - 22
        while scan >= minEOCD {
            if readU32(data, at: scan) == 0x0605_4B50 {
                let commentLen = Int(readU16(data, at: scan + 20))
                if scan + 22 + commentLen == data.count {
                    eocdOffset = scan
                    break
                }
            }
            scan -= 1
        }
        guard let eocd = eocdOffset else { throw SXVCError.protocolError("invalid_features") }
        let entryCount = Int(readU16(data, at: eocd + 10))
        let cdSize = Int(readU32(data, at: eocd + 12))
        let cdOffset = Int(readU32(data, at: eocd + 16))
        guard entryCount > 0, entryCount <= 1024,
              cdOffset >= 0, cdSize >= 0, cdOffset + cdSize <= eocd
        else { throw SXVCError.protocolError("invalid_features") }

        var spkData: Data?
        var melData: Data?
        let spkExpectedBytes = speakerDim * 4 // 768
        let melRowBytes = melBins * 4 // 512

        var cdCursor = cdOffset
        for _ in 0..<entryCount {
            guard cdCursor + 46 <= cdOffset + cdSize,
                  readU32(data, at: cdCursor) == 0x0201_4B50
            else { throw SXVCError.protocolError("invalid_features") }
            let method = readU16(data, at: cdCursor + 10)
            let compSize = Int(readU32(data, at: cdCursor + 20))
            let uncompSize = Int(readU32(data, at: cdCursor + 24))
            let nameLen = Int(readU16(data, at: cdCursor + 28))
            let extraLen = Int(readU16(data, at: cdCursor + 30))
            let commentLen = Int(readU16(data, at: cdCursor + 32))
            let localOffset = Int(readU32(data, at: cdCursor + 42))
            let nameStart = cdCursor + 46
            let nextEntry = nameStart + nameLen + extraLen + commentLen
            guard nextEntry <= cdOffset + cdSize else { throw SXVCError.protocolError("invalid_features") }

            let name = String(decoding: data[nameStart..<(nameStart + nameLen)], as: UTF8.self)
            if method == 0 && compSize == uncompSize && name.contains("/data/") {
                guard localOffset >= 0,
                      localOffset + 30 <= cdOffset,
                      readU32(data, at: localOffset) == 0x0403_4B50
                else { throw SXVCError.protocolError("invalid_features") }
                let localNameLen = Int(readU16(data, at: localOffset + 26))
                let localExtraLen = Int(readU16(data, at: localOffset + 28))
                let payloadStart = localOffset + 30 + localNameLen + localExtraLen
                guard payloadStart >= 0, payloadStart + compSize <= cdOffset else {
                    throw SXVCError.protocolError("invalid_features")
                }
                let entryBytes = data.subdata(in: payloadStart..<(payloadStart + compSize))
                if compSize == spkExpectedBytes && spkData == nil {
                    spkData = entryBytes
                } else if compSize >= melRowBytes && compSize % melRowBytes == 0 && melData == nil {
                    melData = entryBytes
                }
            }
            cdCursor = nextEntry
        }

        guard let spkBytes = spkData, let melBytes = melData else {
            throw SXVCError.protocolError("invalid_features")
        }
        let sourceFrames = melBytes.count / melRowBytes
        guard sourceFrames >= 1, sourceFrames <= 4096 else {
            throw SXVCError.protocolError("invalid_features")
        }
        let spk = readFloat32Array(spkBytes, offset: 0, count: speakerDim)
        let rawMel = readFloat32Array(melBytes, offset: 0, count: melBins * sourceFrames)
        let mel = fitFrameCondition(rawMel, sourceFrames: sourceFrames)
        return try XVCFeatureBlob(spkEmb: spk, frameCondition: mel)
    }

    private static func fitFrameCondition(_ rawMel: [Float], sourceFrames: Int) -> [Float] {
        if sourceFrames == staticMelFrames {
            return rawMel
        }
        var out = [Float](repeating: 0, count: melBins * staticMelFrames)
        for m in 0..<melBins {
            let srcRow = m * sourceFrames
            let dstRow = m * staticMelFrames
            for t in 0..<staticMelFrames {
                out[dstRow + t] = rawMel[srcRow + (t % sourceFrames)]
            }
        }
        return out
    }

    private static func readFloat32Array(_ data: Data, offset: Int, count: Int) -> [Float] {
        var result = [Float](repeating: 0, count: count)
        var pos = offset
        for i in 0..<count {
            result[i] = Float(bitPattern: readU32(data, at: pos))
            pos += 4
        }
        return result
    }

    private static func readU16(_ data: Data, at offset: Int) -> UInt16 {
        var value: UInt16 = 0
        _ = withUnsafeMutableBytes(of: &value) { data.copyBytes(to: $0, from: offset..<(offset + 2)) }
        return UInt16(littleEndian: value)
    }

    private static func readU32(_ data: Data, at offset: Int) -> UInt32 {
        var value: UInt32 = 0
        _ = withUnsafeMutableBytes(of: &value) { data.copyBytes(to: $0, from: offset..<(offset + 4)) }
        return UInt32(littleEndian: value)
    }
}

/// Pure Swift + Accelerate/vDSP enrollment feature extractors matching X-VC:
/// 1) 128-bin Slaney Mel (`frame_condition`, static `[1, 128, 253]`).
/// 2) 80-bin Kaldi FBank (`fbank`, `[1, T, 80]`) for ERes2Net speaker embedding.
public enum XVCEnrollmentDSP {
    public static func computeSlaneyMel128(pcm16k: [Float]) -> [Float] {
        let sampleRate = 16000.0
        let nFFT = 1024
        let winLen = 640
        let hop = 320
        let pad = nFFT / 2
        let nBins = nFFT / 2 + 1
        let nMels = XVCFeatureBlob.melBins
        let targetFrames = XVCFeatureBlob.staticMelFrames

        let signal = pcm16k.isEmpty ? [Float](repeating: 0, count: nFFT) : pcm16k
        let padded = reflectPad(signal, pad: pad)
        let rawFrames = max(1, (padded.count - nFFT) / hop + 1)

        // Periodic Hann window of length 640 zero-padded centered in 1024
        var window = [Float](repeating: 0, count: nFFT)
        let leftPad = (nFFT - winLen) / 2
        for i in 0..<winLen {
            window[leftPad + i] = Float(0.5 * (1.0 - cos(2.0 * .pi * Double(i) / Double(winLen))))
        }

        let fb = slaneyMelFilterbank(sampleRate: sampleRate, nFFT: nFFT, nMels: nMels, fMin: 10.0, fMax: 8000.0)
        var rawMel = [Float](repeating: 0, count: nMels * rawFrames)
        let log2n = vDSP_Length(log2(Double(nFFT)))
        guard let fftSetup = vDSP_create_fftsetup(log2n, FFTRadix(kFFTRadix2)) else {
            return [Float](repeating: 0, count: nMels * targetFrames)
        }
        defer { vDSP_destroy_fftsetup(fftSetup) }

        var frameBuf = [Float](repeating: 0, count: nFFT)
        var real = [Float](repeating: 0, count: nFFT / 2)
        var imag = [Float](repeating: 0, count: nFFT / 2)
        var mag = [Float](repeating: 0, count: nBins)
        var maxDB: Float = -.greatestFiniteMagnitude

        for t in 0..<rawFrames {
            let start = t * hop
            for i in 0..<nFFT {
                frameBuf[i] = padded[start + i] * window[i]
            }
            real.withUnsafeMutableBufferPointer { rPtr in
                imag.withUnsafeMutableBufferPointer { iPtr in
                    var split = DSPSplitComplex(realp: rPtr.baseAddress!, imagp: iPtr.baseAddress!)
                    frameBuf.withUnsafeBytes { raw in
                        let complexPtr = raw.bindMemory(to: DSPComplex.self)
                        vDSP_ctoz(complexPtr.baseAddress!, 2, &split, 1, vDSP_Length(nFFT / 2))
                    }
                    vDSP_fft_zrip(fftSetup, &split, 1, log2n, FFTDirection(FFT_FORWARD))
                    // vDSP_fft_zrip scales output by 2x
                    let dc = abs(split.realp[0]) * 0.5
                    let nyq = abs(split.imagp[0]) * 0.5
                    mag[0] = dc
                    mag[nBins - 1] = nyq
                    for k in 1..<(nBins - 1) {
                        let re = split.realp[k] * 0.5
                        let im = split.imagp[k] * 0.5
                        mag[k] = sqrt(re * re + im * im)
                    }
                }
            }
            for m in 0..<nMels {
                let rowOffset = m * nBins
                var energy: Float = 0
                vDSP_dotpr(mag, 1, Array(fb[rowOffset..<(rowOffset + nBins)]), 1, &energy, vDSP_Length(nBins))
                let db = 20.0 * log10(max(energy, 0) + 1e-9)
                rawMel[m * rawFrames + t] = db
                if db > maxDB { maxDB = db }
            }
        }

        let floorDB = maxDB.isFinite ? (maxDB - 80.0) : -80.0
        var staticMel = [Float](repeating: floorDB, count: nMels * targetFrames)
        for m in 0..<nMels {
            for t in 0..<targetFrames {
                let srcFrame = t % rawFrames
                let clamped = max(floorDB, rawMel[m * rawFrames + srcFrame])
                staticMel[m * targetFrames + t] = clamped
            }
        }
        return staticMel
    }

    public static func computeKaldiFBank80(pcm16k: [Float]) -> (frames: Int, data: [Float]) {
        let sampleRate = 16000.0
        let frameLen = 400 // 25 ms
        let frameShift = 160 // 10 ms
        let nFFT = 512
        let nBins = nFFT / 2 + 1
        let nMels = 80

        let signal = pcm16k.count >= frameLen ? pcm16k : (pcm16k + [Float](repeating: 0, count: frameLen - pcm16k.count))
        let numFrames = min(1500, max(32, (signal.count - frameLen) / frameShift + 1))

        // Povey window = Hann^0.85
        var window = [Float](repeating: 0, count: frameLen)
        for i in 0..<frameLen {
            let hann = 0.5 - 0.5 * cos(2.0 * .pi * Double(i) / Double(frameLen - 1))
            window[i] = Float(pow(max(hann, 0), 0.85))
        }

        let fb = htkMelFilterbank(sampleRate: sampleRate, nFFT: nFFT, nMels: nMels, fMin: 20.0, fMax: 8000.0)
        var out = [Float](repeating: 0, count: numFrames * nMels)
        let log2n = vDSP_Length(log2(Double(nFFT)))
        guard let fftSetup = vDSP_create_fftsetup(log2n, FFTRadix(kFFTRadix2)) else {
            return (numFrames, out)
        }
        defer { vDSP_destroy_fftsetup(fftSetup) }

        var frameBuf = [Float](repeating: 0, count: nFFT)
        var real = [Float](repeating: 0, count: nFFT / 2)
        var imag = [Float](repeating: 0, count: nFFT / 2)
        var power = [Float](repeating: 0, count: nBins)

        for t in 0..<numFrames {
            let start = t * frameShift
            var mean: Float = 0
            for i in 0..<frameLen {
                let idx = start + i
                mean += idx < signal.count ? signal[idx] : 0
            }
            mean /= Float(frameLen)

            for i in 0..<nFFT { frameBuf[i] = 0 }
            var prev: Float = 0
            for i in 0..<frameLen {
                let idx = start + i
                let raw = (idx < signal.count ? signal[idx] : 0) - mean
                let pre = i == 0 ? raw * (1.0 - 0.97) : raw - 0.97 * prev
                prev = raw
                frameBuf[i] = pre * window[i]
            }

            real.withUnsafeMutableBufferPointer { rPtr in
                imag.withUnsafeMutableBufferPointer { iPtr in
                    var split = DSPSplitComplex(realp: rPtr.baseAddress!, imagp: iPtr.baseAddress!)
                    frameBuf.withUnsafeBytes { raw in
                        let complexPtr = raw.bindMemory(to: DSPComplex.self)
                        vDSP_ctoz(complexPtr.baseAddress!, 2, &split, 1, vDSP_Length(nFFT / 2))
                    }
                    vDSP_fft_zrip(fftSetup, &split, 1, log2n, FFTDirection(FFT_FORWARD))
                    let dc = split.realp[0] * 0.5
                    let nyq = split.imagp[0] * 0.5
                    power[0] = dc * dc
                    power[nBins - 1] = nyq * nyq
                    for k in 1..<(nBins - 1) {
                        let re = split.realp[k] * 0.5
                        let im = split.imagp[k] * 0.5
                        power[k] = re * re + im * im
                    }
                }
            }
            for m in 0..<nMels {
                let rowOffset = m * nBins
                var energy: Float = 0
                for k in 0..<nBins { energy += power[k] * fb[rowOffset + k] }
                out[t * nMels + m] = log(max(energy, 1e-10))
            }
        }

        // Per-utterance cepstral mean normalization (CMN)
        for m in 0..<nMels {
            var sum: Float = 0
            for t in 0..<numFrames { sum += out[t * nMels + m] }
            let mean = sum / Float(numFrames)
            for t in 0..<numFrames { out[t * nMels + m] -= mean }
        }
        return (numFrames, out)
    }

    private static func reflectPad(_ x: [Float], pad: Int) -> [Float] {
        guard x.count > 1 else {
            return [Float](repeating: x.first ?? 0, count: x.count + 2 * pad)
        }
        var out = [Float](repeating: 0, count: x.count + 2 * pad)
        let last = x.count - 1
        for i in 0..<pad {
            let src = min(last, abs(pad - i) % max(1, last))
            out[i] = x[src]
        }
        for i in 0..<x.count {
            out[pad + i] = x[i]
        }
        for i in 0..<pad {
            let mirror = max(0, last - 1 - (i % max(1, last)))
            out[pad + x.count + i] = x[mirror]
        }
        return out
    }

    private static func hzToSlaneyMel(_ hz: Double) -> Double {
        let fMin = 0.0
        let fSp = 200.0 / 3.0
        let minLogHz = 1000.0
        let minLogMel = (minLogHz - fMin) / fSp
        let logStep = log(6.4) / 27.0
        if hz >= minLogHz {
            return minLogMel + log(hz / minLogHz) / logStep
        }
        return (hz - fMin) / fSp
    }

    private static func slaneyMelToHz(_ mel: Double) -> Double {
        let fMin = 0.0
        let fSp = 200.0 / 3.0
        let minLogHz = 1000.0
        let minLogMel = (minLogHz - fMin) / fSp
        let logStep = log(6.4) / 27.0
        if mel >= minLogMel {
            return minLogHz * exp(logStep * (mel - minLogMel))
        }
        return fMin + fSp * mel
    }

    private static func slaneyMelFilterbank(
        sampleRate: Double,
        nFFT: Int,
        nMels: Int,
        fMin: Double,
        fMax: Double
    ) -> [Float] {
        let nBins = nFFT / 2 + 1
        let melMin = hzToSlaneyMel(fMin)
        let melMax = hzToSlaneyMel(fMax)
        let melPoints = (0...(nMels + 1)).map { i in
            melMin + (melMax - melMin) * Double(i) / Double(nMels + 1)
        }
        let hzPoints = melPoints.map(slaneyMelToHz)
        let fftFreqs = (0..<nBins).map { Double($0) * sampleRate / Double(nFFT) }
        var fb = [Float](repeating: 0, count: nMels * nBins)
        for m in 0..<nMels {
            let fLeft = hzPoints[m]
            let fCenter = hzPoints[m + 1]
            let fRight = hzPoints[m + 2]
            let enorm = 2.0 / max(fRight - fLeft, 1e-12)
            for k in 0..<nBins {
                let f = fftFreqs[k]
                let lower = (f - fLeft) / max(fCenter - fLeft, 1e-12)
                let upper = (fRight - f) / max(fRight - fCenter, 1e-12)
                fb[m * nBins + k] = Float(max(0.0, min(lower, upper)) * enorm)
            }
        }
        return fb
    }

    private static func htkMelFilterbank(
        sampleRate: Double,
        nFFT: Int,
        nMels: Int,
        fMin: Double,
        fMax: Double
    ) -> [Float] {
        let nBins = nFFT / 2 + 1
        func hzToMel(_ f: Double) -> Double { 1127.0 * log(1.0 + f / 700.0) }
        func melToHz(_ m: Double) -> Double { 700.0 * (exp(m / 1127.0) - 1.0) }
        let melMin = hzToMel(fMin)
        let melMax = hzToMel(fMax)
        let hzPoints = (0...(nMels + 1)).map { i in
            melToHz(melMin + (melMax - melMin) * Double(i) / Double(nMels + 1))
        }
        let fftFreqs = (0..<nBins).map { Double($0) * sampleRate / Double(nFFT) }
        var fb = [Float](repeating: 0, count: nMels * nBins)
        for m in 0..<nMels {
            let fLeft = hzPoints[m]
            let fCenter = hzPoints[m + 1]
            let fRight = hzPoints[m + 2]
            for k in 0..<nBins {
                let f = fftFreqs[k]
                let lower = (f - fLeft) / max(fCenter - fLeft, 1e-12)
                let upper = (fRight - f) / max(fRight - fCenter, 1e-12)
                fb[m * nBins + k] = Float(max(0.0, min(lower, upper)))
            }
        }
        return fb
    }
}
