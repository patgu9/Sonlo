import math
import struct

try:
    import numpy as np
    import soxr
except ImportError:
    soxr = None

WINDOW = 3840
HISTORY = 6400
OVERLAP = 320


class SampleCountMismatchError(ValueError):
    pass


def unpack_pcm(pcm):
    return [v / 32768 for (v,) in struct.iter_unpack("<h", pcm)]


class Resampler:
    def __init__(self, source, target):
        self.stream = soxr.ResampleStream(source, target, 1, quality="QQ") if soxr else None
        self.source = source
        self.target = target
        self.phase = 0
        self.previous = 0.0

    def process(self, data, last=False):
        if self.stream is not None:
            return self.stream.resample_chunk(np.asarray(data, dtype=np.float32), last=last).tolist()
        result = []
        for value in data:
            self.phase += self.target
            while self.phase >= self.source:
                self.phase -= self.source
                result.append(value + (self.previous - value) * self.phase / self.target)
            self.previous = value
        return result


class Conditioner:
    def __init__(self):
        k = math.tan(math.pi * 40 / 24000)
        self.b = 1 / (1 + math.sqrt(2) * k + k * k)
        self.a1 = 2 * (k * k - 1) * self.b
        self.a2 = (1 - math.sqrt(2) * k + k * k) * self.b
        self.z1 = self.z2 = 0.0
        self.power = 0.01
        self.alpha = 1 - math.exp(-1 / (0.05 * 24000))

    def process(self, data):
        output = []
        for x in data:
            y = self.b * x + self.z1
            self.z1 = -2 * self.b * x - self.a1 * y + self.z2
            self.z2 = self.b * x - self.a2 * y
            self.power += self.alpha * (y * y - self.power)
            output.append(math.tanh(y * min(4, 0.1 / math.sqrt(max(self.power, 1e-10)))))
        return output


class StreamState:
    def __init__(self, step_ms, adapter):
        self.adapter = adapter
        self.context = adapter.begin_turn()
        self.step16 = step_ms * 16
        self.filter = Conditioner()
        self.down = Resampler(24000, 16000)
        self.up = Resampler(16000, 24000)
        self.input_samples = self.emitted_samples = self.processed = 0
        self.buffer = [0.0] * HISTORY
        self.tail = []
        self.next_window = 5760

    def _step(self):
        window = self.buffer[: HISTORY + WINDOW]
        window.extend([0.0] * (HISTORY + WINDOW - len(window)))
        result = self.adapter.step(self.context, window)
        end = HISTORY + self.step16
        if len(result) < end + OVERLAP:
            raise SampleCountMismatchError
        chunk = list(result[HISTORY:end])
        for i, old in enumerate(self.tail):
            weight = 0.5 + 0.5 * math.cos(math.pi * i / OVERLAP)
            chunk[i] += weight * (old - chunk[i])
        self.tail = result[end : end + OVERLAP]
        del self.buffer[: self.step16]
        self.processed += self.step16 * 3 // 2
        self.next_window += self.step16 * 3 // 2
        return self.up.process(chunk)

    def _pack(self, data):
        self.emitted_samples += len(data)
        return struct.pack(f"<{len(data)}h", *(max(-32768, min(32767, round(x * 32768))) for x in data))

    def submit(self, pcm):
        self.input_samples += len(pcm) // 2
        self.buffer.extend(self.down.process(self.filter.process(unpack_pcm(pcm))))
        output = []
        while self.input_samples >= self.next_window:
            output.extend(self._step())
        return self._pack(output)

    def drain(self):
        remaining = self.input_samples - self.emitted_samples
        self.buffer.extend(self.down.process([], last=True))
        output = []
        while self.processed < self.input_samples:
            output.extend(self._step())
        output.extend(self.up.process(self.adapter.drain(self.context), last=True))
        if len(output) < remaining or remaining < 0:
            raise SampleCountMismatchError
        return self._pack(output[:remaining])

    def cancel(self):
        self.adapter.cancel_turn(self.context)
