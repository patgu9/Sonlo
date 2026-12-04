#!/usr/bin/env python3
"""Generate Sonlo's Neural TTS functional test audio fixtures.

Uses Microsoft Edge Neural TTS (`edge-tts` via `uvx`) to synthesize natural
multilingual human speech, decodes to PCM16 WAV via macOS `afconvert`, and
applies deterministic acoustic compositions (leading silence, soft attenuation,
mid-sentence pause, out-of-phase stereo, keyclick impulse negative control) for
Sonlo's Phase 0 / F1-F4 functional test suites.

Outputs:
  - tests/fixtures/tts/*.wav
  - tests/fixtures/tts/manifest.json
"""

from __future__ import annotations

import json
import math
import shutil
import struct
import subprocess
import tempfile
import wave
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / "tests" / "fixtures" / "tts"


def synthesize_tts_pcm16(
    voice: str,
    text: str,
    sample_rate: int = 16_000,
    rate: str = "+0%",
    pitch: str = "+0Hz",
) -> list[int]:
    """Synthesize text using edge-tts Neural voice and decode to mono PCM16 samples."""
    with tempfile.TemporaryDirectory(prefix="sonlo_tts_") as tmp:
        mp3_path = Path(tmp) / "speech.mp3"
        wav_path = Path(tmp) / "speech.wav"

        cmd_tts = [
            "uvx",
            "--from",
            "edge-tts",
            "edge-tts",
            "--voice",
            voice,
            f"--rate={rate}",
            f"--pitch={pitch}",
            "--text",
            text,
            "--write-media",
            str(mp3_path),
        ]
        subprocess.run(cmd_tts, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

        cmd_conv = [
            "afconvert",
            "-f",
            "WAVE",
            "-d",
            f"LEI16@{sample_rate}",
            "-c",
            "1",
            str(mp3_path),
            str(wav_path),
        ]
        subprocess.run(cmd_conv, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

        with wave.open(str(wav_path), "rb") as w:
            assert w.getframerate() == sample_rate
            assert w.getnchannels() == 1
            assert w.getsampwidth() == 2
            n = w.getnframes()
            raw = w.readframes(n)
            return list(struct.unpack(f"<{n}h", raw))


def trim_silence(samples: list[int], threshold: int = 180, pad_samples: int = 800) -> list[int]:
    """Trim leading and trailing near-silence while keeping small natural padding."""
    active_indices = [i for i, s in enumerate(samples) if abs(s) >= threshold]
    if not active_indices:
        return samples
    start = max(0, active_indices[0] - pad_samples)
    end = min(len(samples), active_indices[-1] + 1 + pad_samples)
    return samples[start:end]


def scale_samples(samples: list[int], gain: float) -> list[int]:
    return [max(-32768, min(32767, int(round(s * gain)))) for s in samples]


def deterministic_ambient_noise(sample_rate: int, ms: int, amp: float = 0.001) -> list[int]:
    """Deterministic low-level room floor matching sonlo-audio's P0-5 test harness."""
    n = (sample_rate * ms) // 1000
    out: list[int] = []
    for i in range(n):
        x = math.sin(i * 12.9898) * 43758.547
        x = (x - math.floor(x)) * 2.0 - 1.0
        val = max(-1.0, min(1.0, x * amp))
        out.append(int(round(val * 32767.0)))
    return out


def inject_keyclick(samples: list[int], sample_rate: int, at_ms: int) -> list[int]:
    """Inject a sharp ~2 ms mechanical keyclick transient spike."""
    buf = list(samples)
    idx = (sample_rate * at_ms) // 1000
    spike_len = max(1, (sample_rate * 2) // 1000)  # 2 ms (~32 samples @ 16 kHz)
    for k in range(spike_len):
        if idx + k < len(buf):
            decay = 1.0 - (k / float(spike_len))
            val = 0.45 * decay if (k % 2 == 0) else -0.45 * decay
            buf[idx + k] = int(round(val * 32767.0))
    return buf


def write_wav(path: Path, sample_rate: int, channels: int, interleaved_pcm16: list[int]) -> dict[str, Any]:
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as w:
        w.setnchannels(channels)
        w.setsampwidth(2)
        w.setframerate(sample_rate)
        w.writeframes(struct.pack(f"<{len(interleaved_pcm16)}h", *interleaved_pcm16))

    frames = len(interleaved_pcm16) // channels
    ch0 = interleaved_pcm16[0::channels]
    rms = math.sqrt(sum((s / 32768.0) ** 2 for s in ch0) / max(1, len(ch0)))
    peak = max((abs(s) for s in ch0), default=0) / 32768.0
    return {
        "sample_rate": sample_rate,
        "channels": channels,
        "frames": frames,
        "duration_ms": (frames * 1000) // sample_rate,
        "ch0_rms": round(rms, 5),
        "ch0_peak": round(peak, 5),
        "size_bytes": path.stat().st_size,
    }


def main() -> None:
    if shutil.which("uvx") is None:
        raise RuntimeError("uvx is required to run edge-tts")
    if shutil.which("afconvert") is None:
        raise RuntimeError("afconvert (macOS) is required to decode TTS audio to PCM16 WAV")

    OUT_DIR.mkdir(parents=True, exist_ok=True)
    fixtures: list[dict[str, Any]] = []

    def add_fixture(
        fid: str,
        filename: str,
        category: str,
        tts_model: str,
        voice: str,
        text: str,
        source_lang: str,
        target_lang: str,
        expected_speech_confirmed: bool,
        requirements: list[str],
        notes: str,
        sample_rate: int,
        channels: int,
        interleaved: list[int],
    ) -> None:
        stats = write_wav(OUT_DIR / filename, sample_rate, channels, interleaved)
        entry = {
            "id": fid,
            "file": filename,
            "category": category,
            "tts_model": tts_model,
            "voice": voice,
            "text": text,
            "source_lang": source_lang,
            "target_lang": target_lang,
            "expected_speech_confirmed": expected_speech_confirmed,
            "requirements": requirements,
            "notes": notes,
            **stats,
        }
        fixtures.append(entry)
        print(
            f"[OK] {filename:<38} sr={sample_rate:>5} ch={channels} "
            f"dur={stats['duration_ms']:>4}ms rms={stats['ch0_rms']:.4f} peak={stats['ch0_peak']:.4f}"
        )

    # 1. Standard Mandarin meeting sentence (ZH -> EN)
    s1 = trim_silence(
        synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "大家好，我们先把发布时间定在周五。"),
        pad_samples=1600,
    )
    add_fixture(
        fid="zh_meeting_release",
        filename="01_zh_meeting_release.wav",
        category="speech_standard",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-XiaoxiaoNeural",
        text="大家好，我们先把发布时间定在周五。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["F3-E2", "P0-1", "SC1"],
        notes="Standard Mandarin meeting utterance at native 16 kHz mono PCM16.",
        sample_rate=16_000,
        channels=1,
        interleaved=s1,
    )

    # 2. Short Mandarin confirmation ("好的")
    s2 = trim_silence(
        synthesize_tts_pcm16("zh-CN-YunxiNeural", "好的", rate="+15%"),
        pad_samples=800,
    )
    add_fixture(
        fid="zh_short_confirm_hao",
        filename="02_zh_short_confirm_hao.wav",
        category="speech_short_word",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-YunxiNeural",
        text="好的",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["P0-5", "TR23"],
        notes="Short Mandarin confirmation word verifying onset preservation without silent discard.",
        sample_rate=16_000,
        channels=1,
        interleaved=s2,
    )

    # 3. 2.0 s ambient silence followed by soft spoken "Yes"
    yes_raw = trim_silence(
        synthesize_tts_pcm16("en-US-JennyNeural", "Yes.", rate="+25%"),
        threshold=240,
        pad_samples=240,
    )
    yes_soft = scale_samples(yes_raw, 0.35)
    s3 = (
        deterministic_ambient_noise(16_000, 2000, amp=0.001)
        + yes_soft
        + deterministic_ambient_noise(16_000, 80, amp=0.001)
    )
    add_fixture(
        fid="en_short_yes_after_2s_silence",
        filename="03_en_short_yes_after_2s_silence.wav",
        category="preroll_boundary",
        tts_model="edge-tts (Azure Neural TTS) + 2.0s room floor",
        voice="en-US-JennyNeural",
        text="Yes.",
        source_lang="en-US",
        target_lang="zh-CN",
        expected_speech_confirmed=True,
        requirements=["P0-5", "TR23"],
        notes="2.0 s ambient silence followed by attenuated soft 'Yes.' to verify 300 ms rolling pre-roll overwrites stale silence while preserving soft onset.",
        sample_rate=16_000,
        channels=1,
        interleaved=s3,
    )

    # 4. Chinese-English code-switching utterance (F3-E11)
    s4 = trim_silence(
        synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "这个 API 的 latency 偏高，我们明天排查。"),
        pad_samples=1600,
    )
    add_fixture(
        fid="zh_en_codemix_api",
        filename="04_zh_en_codemix_api.wav",
        category="speech_codemix",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-XiaoxiaoNeural",
        text="这个 API 的 latency 偏高，我们明天排查。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["F3-E11", "F3-AC5"],
        notes="Mandarin/English code-mixed technical meeting utterance.",
        sample_rate=16_000,
        channels=1,
        interleaved=s4,
    )

    # 5. Speaking target language directly (echoTargetLanguage = true, F3-E13)
    s5 = trim_silence(
        synthesize_tts_pcm16("en-US-GuyNeural", "Sounds good, let's proceed with the release."),
        pad_samples=1600,
    )
    add_fixture(
        fid="en_echo_target_lang",
        filename="05_en_echo_target_lang.wav",
        category="speech_target_echo",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="en-US-GuyNeural",
        text="Sounds good, let's proceed with the release.",
        source_lang="en-US",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["F3-E13", "P0-1"],
        notes="Direct English speech when target language is English (echoTargetLanguage=true).",
        sample_rate=16_000,
        channels=1,
        interleaved=s5,
    )

    # 6. Japanese source utterance (F2-E7 auto language detection)
    s6 = trim_silence(
        synthesize_tts_pcm16("ja-JP-NanamiNeural", "資料を共有します。"),
        pad_samples=1600,
    )
    add_fixture(
        fid="ja_document_share",
        filename="06_ja_document_share.wav",
        category="speech_multilingual",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="ja-JP-NanamiNeural",
        text="資料を共有します。",
        source_lang="ja-JP",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["F2-E7", "F2-AC2"],
        notes="Japanese meeting utterance verifying auto source-language detection without switching config.",
        sample_rate=16_000,
        channels=1,
        interleaved=s6,
    )

    # 7. Korean source utterance (F2-AC2 70+ languages coverage)
    s7 = trim_silence(
        synthesize_tts_pcm16("ko-KR-SunHiNeural", "내일 오전 열 시에 회의하겠습니다."),
        pad_samples=1600,
    )
    add_fixture(
        fid="ko_schedule_confirm",
        filename="07_ko_schedule_confirm.wav",
        category="speech_multilingual",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="ko-KR-SunHiNeural",
        text="내일 오전 열 시에 회의하겠습니다.",
        source_lang="ko-KR",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["F2-AC2"],
        notes="Korean meeting scheduling utterance.",
        sample_rate=16_000,
        channels=1,
        interleaved=s7,
    )

    # 8. 48 kHz mono physical macOS mic capture simulation
    s8 = trim_silence(
        synthesize_tts_pcm16("zh-CN-YunxiNeural", "请看第二页的架构图。", sample_rate=48_000),
        pad_samples=4800,
    )
    add_fixture(
        fid="zh_48khz_mic_capture",
        filename="08_zh_48khz_mic_capture.wav",
        category="resampling_48k",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-YunxiNeural",
        text="请看第二页的架构图。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["F4-E1", "TR10", "resampler"],
        notes="48 kHz mono PCM16 simulating native macOS CoreAudio mic capture -> 16 kHz rubato resampling.",
        sample_rate=48_000,
        channels=1,
        interleaved=s8,
    )

    # 9. 44.1 kHz mono USB/Bluetooth mic capture simulation (non-integer ratio -> 16 kHz)
    s9 = trim_silence(
        synthesize_tts_pcm16("en-US-JennyNeural", "Can everyone hear me clearly?", sample_rate=44_100),
        pad_samples=4410,
    )
    add_fixture(
        fid="en_44k1_mic_capture",
        filename="09_en_44k1_mic_capture.wav",
        category="resampling_44k1",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="en-US-JennyNeural",
        text="Can everyone hear me clearly?",
        source_lang="en-US",
        target_lang="zh-CN",
        expected_speech_confirmed=True,
        requirements=["resampler"],
        notes="44.1 kHz mono PCM16 verifying non-integer ratio anti-aliased resampling to 16 kHz.",
        sample_rate=44_100,
        channels=1,
        interleaved=s9,
    )

    # 10. 48 kHz stereo with inverted right channel (R = -L) for TR11 channel-0 extraction
    s10_mono = trim_silence(
        synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "我同意这个方案。", sample_rate=48_000),
        pad_samples=4800,
    )
    s10_stereo: list[int] = []
    for sample in s10_mono:
        inv = -32767 if sample == -32768 else -sample
        s10_stereo.append(sample)
        s10_stereo.append(inv)
    add_fixture(
        fid="zh_stereo_inverted_phase",
        filename="10_zh_stereo_inverted_phase.wav",
        category="stereo_channel_zero",
        tts_model="edge-tts (Azure Neural TTS) + inverted R=-L stereo",
        voice="zh-CN-XiaoxiaoNeural",
        text="我同意这个方案。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["TR11", "F2-E7"],
        notes="48 kHz stereo WAV with exact inverted phase on channel 1 (R = -L); naive (L+R)/2 downmix cancels to zero, while deterministic channel-0 extraction preserves full speech.",
        sample_rate=48_000,
        channels=2,
        interleaved=s10_stereo,
    )

    # 11. Longer multi-clause utterance with a natural 600 ms mid-sentence pause
    clause_a = trim_silence(
        synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "今天发布风险最大的是哪块？"),
        pad_samples=800,
    )
    clause_b = trim_silence(
        synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "我们需要再核对一次回滚方案。"),
        pad_samples=800,
    )
    s11 = clause_a + deterministic_ambient_noise(16_000, 600, amp=0.0008) + clause_b
    add_fixture(
        fid="zh_long_with_pause",
        filename="11_zh_long_with_pause.wav",
        category="speech_multi_clause",
        tts_model="edge-tts (Azure Neural TTS) + 600ms internal pause",
        voice="zh-CN-XiaoxiaoNeural",
        text="今天发布风险最大的是哪块？……我们需要再核对一次回滚方案。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["F3-E6", "F3-E10", "TR7", "TR19"],
        notes="Two Mandarin clauses separated by a 600 ms natural pause for multi-chunk streaming and mid-speech screen-lock safety interruption tests.",
        sample_rate=16_000,
        channels=1,
        interleaved=s11,
    )

    # 12. Negative control: 400 ms quiet room noise + sharp 2 ms mechanical keyclick
    s12 = inject_keyclick(deterministic_ambient_noise(16_000, 400, amp=0.001), 16_000, at_ms=120)
    add_fixture(
        fid="edge_keyclick_and_quiet_tap",
        filename="12_edge_keyclick_and_quiet_tap.wav",
        category="negative_silent_discard",
        tts_model="synthetic acoustic edge fixture",
        voice="none",
        text="",
        source_lang="none",
        target_lang="en",
        expected_speech_confirmed=False,
        requirements=["F3-E4", "P0-5", "TR23"],
        notes="Negative control: 400 ms quiet room floor with a sharp 2 ms keyclick impulse at 120 ms. Must be silently discarded with 0 uplink audio and 0 billing.",
        sample_rate=16_000,
        channels=1,
        interleaved=s12,
    )

    manifest = {
        "schema_version": 1,
        "generator": "scripts/generate-tts-fixtures.py",
        "tts_engine": "edge-tts (Microsoft Azure Neural TTS)",
        "fixture_count": len(fixtures),
        "fixtures": fixtures,
    }
    manifest_path = OUT_DIR / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

    total_kb = sum(f["size_bytes"] for f in fixtures) / 1024.0
    print(f"\nGenerated {len(fixtures)} fixtures ({total_kb:.1f} KiB total) -> {manifest_path}")


if __name__ == "__main__":
    main()
