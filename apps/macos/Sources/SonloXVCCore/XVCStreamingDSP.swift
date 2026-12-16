import Foundation

public enum XVCDSPConstants {
    public static let windowSamples = 3840
    public static let historySamples = 6400
    public static let totalWindowSamples = historySamples + windowSamples // 10240 (640 ms @ 16 kHz)
    public static let overlapSamples = 320
    public static let firstWindow24k = 5760
}

public func unpackPCM16LE(_ data: Data) -> [Float] {
    let count = data.count / 2
    guard count > 0 else { return [] }
    var out = [Float](repeating: 0, count: count)
    data.withUnsafeBytes { raw in
        for i in 0..<count {
            let lo = UInt16(raw[i * 2])
            let hi = UInt16(raw[i * 2 + 1])
            let sample = Int16(bitPattern: lo | (hi << 8))
            out[i] = Float(sample) / 32768.0
        }
    }
    return out
}

public func packPCM16LE(_ samples: [Float]) -> Data {
    var data = Data(capacity: samples.count * 2)
    for x in samples {
        let clamped = max(-32768, min(32767, Int(lrintf(x * 32768.0))))
        let raw = Int16(clamped).littleEndian
        withUnsafeBytes(of: raw) { data.append(contentsOf: $0) }
    }
    return data
}

/// Stateful causal anti-aliased rational polyphase FIR resampler for 24 kHz <-> 16 kHz (3:2 and 2:3).
/// Produces exact rational chunk sample counts with zero drift, per-phase unity DC gain, and clean flushing.
public final class XVCResampler {
    private let upFactor: Int
    private let downFactor: Int
    private let halfTaps: Int
    private let kernel: [Double]
    private var history: [Double] = []
    private var historyOrigin: Int = 0
    private var outIndex: Int = 0
    private var totalIn: Int = 0

    public init(sourceRate: Int, targetRate: Int) {
        let g = Self.gcd(sourceRate, targetRate)
        self.upFactor = targetRate / g
        self.downFactor = sourceRate / g
        let wings = 12
        self.halfTaps = wings * max(upFactor, downFactor)
        let length = 2 * halfTaps + 1
        let cutoff = 0.45 / Double(max(upFactor, downFactor))
        var coeffs = [Double](repeating: 0, count: length)
        for i in 0..<length {
            let n = Double(i - halfTaps)
            let sinc = n == 0 ? 2.0 * cutoff : sin(2.0 * .pi * cutoff * n) / (.pi * n)
            // Blackman window for > 70 dB stopband attenuation
            let ratio = Double(i) / Double(length - 1)
            let w = 0.42 - 0.5 * cos(2.0 * .pi * ratio) + 0.08 * cos(4.0 * .pi * ratio)
            coeffs[i] = sinc * w
        }
        // Normalize every polyphase sub-filter individually so DC gain is exact 1.0 on all phases.
        for phase in 0..<upFactor {
            var phaseSum = 0.0
            var k = phase
            while k < length {
                phaseSum += coeffs[k]
                k += upFactor
            }
            if abs(phaseSum) > 1e-12 {
                var idx = phase
                while idx < length {
                    coeffs[idx] /= phaseSum
                    idx += upFactor
                }
            }
        }
        self.kernel = coeffs
    }

    public func process(_ input: [Float], last: Bool = false) -> [Float] {
        if !input.isEmpty {
            history.reserveCapacity(history.count + input.count)
            for s in input { history.append(Double(s)) }
            totalIn += input.count
        }
        let span = kernel.count - 1 // 2 * halfTaps
        let targetTotal = last
            ? (totalIn * upFactor + downFactor / 2) / downFactor
            : Int.max
        var out: [Float] = []
        if !last && totalIn > 0 {
            let est = max(0, (totalIn * upFactor) / downFactor - outIndex)
            out.reserveCapacity(est)
        } else if last && targetTotal > outIndex {
            out.reserveCapacity(targetTotal - outIndex)
        }

        while outIndex < targetTotal {
            let u = outIndex * downFactor
            let nMax = u / upFactor // u >= 0, exact floor division
            if !last && nMax >= totalIn {
                break
            }
            let nMin = Self.ceilDiv(u - span, upFactor)
            var acc = 0.0
            if nMin <= nMax {
                let validMin = max(nMin, historyOrigin)
                let validMax = min(nMax, totalIn - 1)
                if validMin <= validMax {
                    for n in validMin...validMax {
                        let k = u - n * upFactor
                        acc += history[n - historyOrigin] * kernel[k]
                    }
                }
            }
            out.append(Float(acc))
            outIndex += 1
        }

        if !last {
            let nextMin = Self.ceilDiv(outIndex * downFactor - span, upFactor)
            let dropCount = max(0, min(history.count, nextMin - historyOrigin))
            if dropCount > 0 {
                history.removeFirst(dropCount)
                historyOrigin += dropCount
            }
        }
        return out
    }

    /// Exact mathematical ceil(numerator / denominator) for positive denominator and any signed numerator.
    private static func ceilDiv(_ numerator: Int, _ denominator: Int) -> Int {
        if numerator >= 0 {
            return (numerator + denominator - 1) / denominator
        }
        return numerator / denominator
    }

    private static func gcd(_ a: Int, _ b: Int) -> Int {
        var x = abs(a)
        var y = abs(b)
        while y != 0 {
            let t = x % y
            x = y
            y = t
        }
        return max(1, x)
    }
}

/// Exact port of `workers/xvc/dsp.py` `Conditioner`: 40 Hz 2nd-order Butterworth HPF + causal 50 ms RMS AGC.
public final class XVCConditioner {
    private let b: Double
    private let a1: Double
    private let a2: Double
    private var z1: Double = 0.0
    private var z2: Double = 0.0
    private var power: Double = 0.01
    private let alpha: Double

    public init(sampleRate: Double = 24000.0) {
        let k = tan(.pi * 40.0 / sampleRate)
        let b0 = 1.0 / (1.0 + sqrt(2.0) * k + k * k)
        self.b = b0
        self.a1 = 2.0 * (k * k - 1.0) * b0
        self.a2 = (1.0 - sqrt(2.0) * k + k * k) * b0
        self.alpha = 1.0 - exp(-1.0 / (0.05 * sampleRate))
    }

    public func process(_ input: [Float]) -> [Float] {
        var out = [Float](repeating: 0, count: input.count)
        for i in 0..<input.count {
            let x = Double(input[i])
            let y = b * x + z1
            z1 = -2.0 * b * x - a1 * y + z2
            z2 = b * x - a2 * y
            power += alpha * (y * y - power)
            let gain = min(4.0, 0.1 / sqrt(max(power, 1e-10)))
            out[i] = Float(tanh(y * gain))
        }
        return out
    }
}

/// Exact port of `workers/xvc/quality.py` `speaker_consistency`.
public enum XVCSpeakerQuality {
    private static let lags = [1, 4, 8, 16, 32, 48, 64, 96, 128]

    public static func speakerConsistency(pcm24k: Data) -> Double {
        let count = pcm24k.count / 2
        guard count >= 4 else { return 0.0 }
        var samples = [Double](repeating: 0, count: count)
        pcm24k.withUnsafeBytes { raw in
            for i in 0..<count {
                let lo = UInt16(raw[i * 2])
                let hi = UInt16(raw[i * 2 + 1])
                samples[i] = Double(Int16(bitPattern: lo | (hi << 8)))
            }
        }
        let mid = count / 2
        guard let first = profile(samples[0..<mid]),
              let second = profile(samples[mid..<count])
        else { return 0.0 }
        var sqDist = 0.0
        for i in 0..<first.spectrum.count {
            let d = first.spectrum[i] - second.spectrum[i]
            sqDist += d * d
        }
        let distance = sqrt(sqDist) / sqrt(Double(first.spectrum.count))
        let crossingChange = abs(first.rate - second.rate) / max(first.rate, second.rate, 1.0 / 24000.0)
        let levelChange = abs(first.rms - second.rms) / max(first.rms, second.rms)
        return exp(-2.0 * distance * distance - crossingChange * crossingChange - levelChange * levelChange)
    }

    private static func profile(_ slice: ArraySlice<Double>) -> (rms: Double, rate: Double, spectrum: [Double])? {
        let arr = Array(slice)
        guard arr.count > 1 else { return nil }
        var energy = 0.0
        for x in arr { energy += x * x }
        guard energy > 0 else { return nil }
        var crossings = 0
        for i in 0..<(arr.count - 1) where (arr[i] < 0) != (arr[i + 1] < 0) {
            crossings += 1
        }
        var spectrum = [Double](repeating: 0, count: lags.count)
        for (idx, lag) in lags.enumerated() {
            guard lag < arr.count else { continue }
            var acc = 0.0
            for i in 0..<(arr.count - lag) {
                acc += arr[i] * arr[i + lag]
            }
            spectrum[idx] = acc / energy
        }
        return (sqrt(energy / Double(arr.count)), Double(crossings) / Double(arr.count), spectrum)
    }
}

/// Exact port of `workers/xvc/dsp.py` `StreamState` with 0-drift draining and cosine crossfade.
public final class XVCStreamState {
    private let adapter: any XVCModelAdapter
    private let step16: Int
    private let conditioner = XVCConditioner()
    private let down = XVCResampler(sourceRate: 24000, targetRate: 16000)
    private let up = XVCResampler(sourceRate: 16000, targetRate: 24000)
    private var inputSamples = 0
    private var emittedSamples = 0
    private var processed = 0
    private var buffer = [Float](repeating: 0, count: XVCDSPConstants.historySamples)
    private var tail: [Float] = []
    private var nextWindow = XVCDSPConstants.firstWindow24k

    public init(stepMs: Int, adapter: any XVCModelAdapter) {
        self.adapter = adapter
        self.step16 = stepMs * 16
        adapter.beginTurn()
    }

    private func runStep() throws -> [Float] {
        var window = [Float](repeating: 0, count: XVCDSPConstants.totalWindowSamples)
        let copyCount = min(buffer.count, XVCDSPConstants.totalWindowSamples)
        for i in 0..<copyCount { window[i] = buffer[i] }
        let result = try adapter.step(window: window)
        let end = XVCDSPConstants.historySamples + step16
        guard result.count >= end + XVCDSPConstants.overlapSamples else {
            throw SXVCError.sampleCountMismatch
        }
        var chunk = Array(result[XVCDSPConstants.historySamples..<end])
        for i in 0..<min(tail.count, chunk.count) {
            let weight = Float(0.5 + 0.5 * cos(.pi * Double(i) / Double(XVCDSPConstants.overlapSamples)))
            chunk[i] += weight * (tail[i] - chunk[i])
        }
        tail = Array(result[end..<(end + XVCDSPConstants.overlapSamples)])
        let dropCount = min(step16, buffer.count)
        buffer.removeFirst(dropCount)
        processed += (step16 * 3) / 2
        nextWindow += (step16 * 3) / 2
        return up.process(chunk)
    }

    private func pack(_ samples: [Float]) -> Data {
        emittedSamples += samples.count
        return packPCM16LE(samples)
    }

    public func submit(_ pcm24k: Data) throws -> Data {
        inputSamples += pcm24k.count / 2
        let conditioned = conditioner.process(unpackPCM16LE(pcm24k))
        buffer.append(contentsOf: down.process(conditioned))
        var output: [Float] = []
        while inputSamples >= nextWindow {
            output.append(contentsOf: try runStep())
        }
        return pack(output)
    }

    public func drain() throws -> Data {
        let remaining = inputSamples - emittedSamples
        buffer.append(contentsOf: down.process([], last: true))
        var output: [Float] = []
        while processed < inputSamples {
            output.append(contentsOf: try runStep())
        }
        output.append(contentsOf: up.process(adapter.drain(), last: true))
        guard remaining >= 0, output.count >= remaining else {
            throw SXVCError.sampleCountMismatch
        }
        return pack(Array(output.prefix(remaining)))
    }

    public func cancel() {
        adapter.cancelTurn()
    }
}
