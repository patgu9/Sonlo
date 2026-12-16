import math
import sys
from array import array


def _profile(samples):
    energy = sum(x * x for x in samples)
    if not energy:
        return None
    crossings = sum((a < 0) != (b < 0) for a, b in zip(samples, samples[1:], strict=False))
    # Normalized autocorrelation samples the power spectrum at several time scales.
    spectrum = [
        sum(a * b for a, b in zip(samples, samples[lag:], strict=False)) / energy
        for lag in (1, 4, 8, 16, 32, 48, 64, 96, 128)
    ]
    return math.sqrt(energy / len(samples)), crossings / len(samples), spectrum


def speaker_consistency(pcm24k_bytes: bytes) -> float:
    """Estimate spectral stability across halves, without identifying the speaker."""
    samples = array("h", pcm24k_bytes)
    if sys.byteorder != "little":
        samples.byteswap()
    mid = len(samples) // 2
    first, second = _profile(samples[:mid]), _profile(samples[mid:])
    if not first or not second:
        return 0.0
    rms1, rate1, spectrum1 = first
    rms2, rate2, spectrum2 = second
    distance = math.dist(spectrum1, spectrum2) / math.sqrt(len(spectrum1))
    crossing_change = abs(rate1 - rate2) / max(rate1, rate2, 1 / 24000)
    level_change = abs(rms1 - rms2) / max(rms1, rms2)
    return math.exp(-2 * distance**2 - crossing_change**2 - level_change**2)
