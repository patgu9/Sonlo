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

import argparse
import json
import math
import shutil
import struct
import subprocess
import tempfile
import wave
from collections.abc import Callable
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


def inject_keyclick(samples: list[int], sample_rate: int, at_ms: int, peak: float = 0.45) -> list[int]:
    """Inject a sharp ~2 ms mechanical keyclick transient spike."""
    buf = list(samples)
    idx = (sample_rate * at_ms) // 1000
    spike_len = max(1, (sample_rate * 2) // 1000)  # 2 ms (~32 samples @ 16 kHz)
    for k in range(spike_len):
        if idx + k < len(buf):
            decay = 1.0 - (k / float(spike_len))
            val = peak * decay if (k % 2 == 0) else -peak * decay
            buf[idx + k] = max(-32768, min(32767, buf[idx + k] + int(round(val * 32767.0))))
    return buf


def deterministic_hvac_noise(sample_rate: int, ms: int, amp: float = 0.014) -> list[int]:
    """Deterministic low-pass colored noise simulating steady meeting-room HVAC / fan hum."""
    n = (sample_rate * ms) // 1000
    out: list[int] = []
    lp = 0.0
    alpha = 0.09
    for i in range(n):
        x = math.sin(i * 12.9898 + 1.37) * 43758.547
        white = (x - math.floor(x)) * 2.0 - 1.0
        lp = lp + alpha * (white - lp)
        val = max(-1.0, min(1.0, lp * amp * 2.6))
        out.append(int(round(val * 32767.0)))
    return out


def mix_samples(base: list[int], overlay: list[int]) -> list[int]:
    """Mix two PCM16 mono tracks of equal or differing length with clamping."""
    n = max(len(base), len(overlay))
    out: list[int] = []
    for i in range(n):
        a = base[i] if i < len(base) else 0
        b = overlay[i] if i < len(overlay) else 0
        out.append(max(-32768, min(32767, a + b)))
    return out


def overlay_keyboard_typing(samples: list[int], sample_rate: int) -> list[int]:
    """Overlay realistic periodic mechanical keyclicks across a speech track."""
    buf = list(samples)
    total_ms = (len(buf) * 1000) // sample_rate
    t_ms = 140
    step_pattern = [170, 145, 210, 160, 190]
    idx = 0
    while t_ms + 20 < total_ms:
        buf = inject_keyclick(buf, sample_rate, at_ms=t_ms, peak=0.22)
        t_ms += step_pattern[idx % len(step_pattern)]
        idx += 1
    return buf


def read_wav_stats(path: Path) -> dict[str, Any]:
    with wave.open(str(path), "rb") as w:
        sample_rate = w.getframerate()
        channels = w.getnchannels()
        frames = w.getnframes()
        raw = w.readframes(frames)
    interleaved = list(struct.unpack(f"<{frames * channels}h", raw))
    ch0 = interleaved[0::channels]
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
    parser = argparse.ArgumentParser(description="Generate Sonlo Neural TTS functional & meeting test fixtures.")
    parser.add_argument(
        "--only-missing",
        action="store_true",
        help="Reuse existing WAV files on disk and synthesize only missing fixtures.",
    )
    args = parser.parse_args()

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
        build_samples: Callable[[], list[int]],
    ) -> None:
        out_path = OUT_DIR / filename
        if args.only_missing and out_path.is_file():
            stats = read_wav_stats(out_path)
            tag = "SKIP"
        else:
            interleaved = build_samples()
            stats = write_wav(out_path, sample_rate, channels, interleaved)
            tag = "OK"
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
            f"[{tag:<4}] {filename:<44} sr={stats['sample_rate']:>5} ch={stats['channels']} "
            f"dur={stats['duration_ms']:>5}ms rms={stats['ch0_rms']:.4f} peak={stats['ch0_peak']:.4f}"
        )

    # 1. Standard Mandarin meeting sentence (ZH -> EN)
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
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "大家好，我们先把发布时间定在周五。"),
            pad_samples=1600,
        ),
    )

    # 2. Short Mandarin confirmation ("好的")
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
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "好的", rate="+15%"),
            pad_samples=800,
        ),
    )

    # 3. 2.0 s ambient silence followed by soft spoken "Yes"
    def build_s3() -> list[int]:
        yes_raw = trim_silence(
            synthesize_tts_pcm16("en-US-JennyNeural", "Yes.", rate="+25%"),
            threshold=240,
            pad_samples=240,
        )
        yes_soft = scale_samples(yes_raw, 0.35)
        return (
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
        build_samples=build_s3,
    )

    # 4. Chinese-English code-switching utterance (F3-E11)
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
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "这个 API 的 latency 偏高，我们明天排查。"),
            pad_samples=1600,
        ),
    )

    # 5. Speaking target language directly (echoTargetLanguage = true, F3-E13)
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
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("en-US-GuyNeural", "Sounds good, let's proceed with the release."),
            pad_samples=1600,
        ),
    )

    # 6. Japanese source utterance (F2-E7 auto language detection)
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
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("ja-JP-NanamiNeural", "資料を共有します。"),
            pad_samples=1600,
        ),
    )

    # 7. Korean source utterance (F2-AC2 70+ languages coverage)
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
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("ko-KR-SunHiNeural", "내일 오전 열 시에 회의하겠습니다."),
            pad_samples=1600,
        ),
    )

    # 8. 48 kHz mono physical macOS mic capture simulation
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
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "请看第二页的架构图。", sample_rate=48_000),
            pad_samples=4800,
        ),
    )

    # 9. 44.1 kHz mono USB/Bluetooth mic capture simulation (non-integer ratio -> 16 kHz)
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
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("en-US-JennyNeural", "Can everyone hear me clearly?", sample_rate=44_100),
            pad_samples=4410,
        ),
    )

    # 10. 48 kHz stereo with inverted right channel (R = -L) for TR11 channel-0 extraction
    def build_s10() -> list[int]:
        s10_mono = trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "我同意这个方案。", sample_rate=48_000),
            pad_samples=4800,
        )
        s10_stereo: list[int] = []
        for sample in s10_mono:
            inv = -32767 if sample == -32768 else -sample
            s10_stereo.append(sample)
            s10_stereo.append(inv)
        return s10_stereo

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
        build_samples=build_s10,
    )

    # 11. Longer multi-clause utterance with a natural 600 ms mid-sentence pause
    def build_s11() -> list[int]:
        clause_a = trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "今天发布风险最大的是哪块？"),
            pad_samples=800,
        )
        clause_b = trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "我们需要再核对一次回滚方案。"),
            pad_samples=800,
        )
        return clause_a + deterministic_ambient_noise(16_000, 600, amp=0.0008) + clause_b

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
        build_samples=build_s11,
    )

    # 12. Negative control: 400 ms quiet room noise + sharp 2 ms mechanical keyclick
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
        build_samples=lambda: inject_keyclick(deterministic_ambient_noise(16_000, 400, amp=0.001), 16_000, at_ms=120),
    )

    # --- Meeting Scenario Extended Corpus (13..39) ---

    # 13. Single-hold multi-pause thinking (1.5 s + 2.5 s pauses inside one PTT hold)
    def build_s13() -> list[int]:
        p1 = trim_silence(synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "我们先看第一个需求，"), pad_samples=640)
        p2 = trim_silence(synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "这部分接口下周二前能联调完，"), pad_samples=640)
        p3 = trim_silence(synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "测试环境周三部署。"), pad_samples=800)
        return (
            p1
            + deterministic_ambient_noise(16_000, 1500, amp=0.0008)
            + p2
            + deterministic_ambient_noise(16_000, 2500, amp=0.0008)
            + p3
        )

    add_fixture(
        fid="zh_multi_pause_thinking",
        filename="13_zh_multi_pause_thinking.wav",
        category="meeting_intermittent_pause",
        tts_model="edge-tts (Azure Neural TTS) + 1.5s & 2.5s internal pauses",
        voice="zh-CN-XiaoxiaoNeural",
        text="我们先看第一个需求，……这部分接口下周二前能联调完，……测试环境周三部署。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-INT-05", "F3-E6"],
        notes="Three clauses separated by 1.5 s and 2.5 s thinking pauses inside a single PTT hold.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s13,
    )

    # 14. Pre-press 3.0 s ambient silence followed by full meeting sentence
    def build_s14() -> list[int]:
        speech = trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "我也同意，按刚才的排期推进。"),
            pad_samples=800,
        )
        return deterministic_ambient_noise(16_000, 3000, amp=0.001) + speech

    add_fixture(
        fid="zh_delayed_start_after_3s_silence",
        filename="14_zh_delayed_start_after_3s_silence.wav",
        category="meeting_preroll_delay",
        tts_model="edge-tts (Azure Neural TTS) + 3.0s leading room floor",
        voice="zh-CN-YunxiNeural",
        text="我也同意，按刚才的排期推进。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-INT-06", "TR23"],
        notes="3.0 s leading ambient silence while PTT is held before speaking a full Mandarin sentence.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s14,
    )

    # 15. Late PTT release: speech followed by 3.0 s trailing room noise
    def build_s15() -> list[int]:
        speech = trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "今天的结论就先这样，辛苦大家。"),
            pad_samples=800,
        )
        return speech + deterministic_ambient_noise(16_000, 3000, amp=0.001)

    add_fixture(
        fid="zh_trailing_3s_silence_late_release",
        filename="15_zh_trailing_3s_silence_late_release.wav",
        category="meeting_late_release",
        tts_model="edge-tts (Azure Neural TTS) + 3.0s trailing room floor",
        voice="zh-CN-XiaoxiaoNeural",
        text="今天的结论就先这样，辛苦大家。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-INT-07"],
        notes="Mandarin wrap-up followed by 3.0 s trailing room noise simulating late PTT release without hallucination.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s15,
    )

    # 16. Tight tail release with word-order-inverted Mandarin clause
    add_fixture(
        fid="zh_tight_tail_release_inverted",
        filename="16_zh_tight_tail_release_inverted.wav",
        category="meeting_tight_tail",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-YunxiNeural",
        text="把昨天客户在工单里反馈的那个导致登录超时的问题先优先修掉。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-INT-08", "MTG-DOM-05"],
        notes="Word-order-inverted Mandarin sentence trimmed with minimal trailing padding (40 ms) for tight PTT release.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "把昨天客户在工单里反馈的那个导致登录超时的问题先优先修掉。"),
            pad_samples=640,
        ),
    )

    # 17. Long Toggle-mode meeting monologue (~30-35 s with natural breath pauses)
    def build_s17() -> list[int]:
        segments = [
            "各位下午好，我用半分钟同步一下本周的研发进展。",
            "第一部分，核心网关已经完成性能优化，平均响应延迟从三百毫秒降到了一百二十毫秒。",
            "第二部分，安全团队昨天完成了权限审计，所有高危漏洞都已经修复并通过复测。",
            "第三部分，灰度发布的回滚脚本已经演练完毕，如果监控告警触发可以在两分钟内切回旧版本。",
            "如果没有其他问题，我们计划下周一上午十点正式面向北美客户全量上线。",
        ]
        out: list[int] = []
        for idx, seg in enumerate(segments):
            clip = trim_silence(synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", seg), pad_samples=640)
            out.extend(clip)
            if idx + 1 < len(segments):
                out.extend(deterministic_ambient_noise(16_000, 750, amp=0.0008))
        return out

    add_fixture(
        fid="zh_long_monologue_report",
        filename="17_zh_long_monologue_report.wav",
        category="meeting_long_monologue",
        tts_model="edge-tts (Azure Neural TTS) + 750ms breath pauses",
        voice="zh-CN-XiaoxiaoNeural",
        text="各位下午好，我用半分钟同步一下本周的研发进展。第一部分，核心网关已经完成性能优化，平均响应延迟从三百毫秒降到了一百二十毫秒。第二部分，安全团队昨天完成了权限审计，所有高危漏洞都已经修复并通过复测。第三部分，灰度发布的回滚脚本已经演练完毕，如果监控告警触发可以在两分钟内切回旧版本。如果没有其他问题，我们计划下周一上午十点正式面向北美客户全量上线。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-INT-09"],
        notes="~30 s structured meeting monologue with 4 natural breath pauses for Toggle-mode long streaming verification.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s17,
    )

    # 18. Short confirmation phrase ("明白，没问题。")
    add_fixture(
        fid="zh_short_confirm_mingbai",
        filename="18_zh_short_confirm_mingbai.wav",
        category="meeting_micro_utterance",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-YunxiNeural",
        text="明白，没问题。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-MIC-01"],
        notes="Short Mandarin meeting acknowledgement for rapid micro-utterance series.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "明白，没问题。", rate="+10%"),
            pad_samples=800,
        ),
    )

    # 19. Ultra-short confirmation ("对的。")
    add_fixture(
        fid="zh_short_confirm_duide",
        filename="19_zh_short_confirm_duide.wav",
        category="meeting_micro_utterance",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-XiaoxiaoNeural",
        text="对的。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-MIC-01"],
        notes="Two-character Mandarin confirmation verifying onset detection without Vietnamese/Korean misclassification.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "对的。", rate="+15%"),
            pad_samples=800,
        ),
    )

    # 20. Polite meeting interruption ("不好意思打断一下，我补充一点。")
    add_fixture(
        fid="zh_polite_interrupt",
        filename="20_zh_polite_interrupt.wav",
        category="meeting_turn_taking",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-YunxiNeural",
        text="不好意思打断一下，我补充一点。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-MIC-02"],
        notes="Polite meeting barge-in phrase testing low TTFA and accurate intent.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "不好意思打断一下，我补充一点。"),
            pad_samples=1200,
        ),
    )

    # 21. Spoken fillers and mid-sentence self-correction
    add_fixture(
        fid="zh_filler_self_correction",
        filename="21_zh_filler_self_correction.wav",
        category="meeting_disfluency",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-XiaoxiaoNeural",
        text="呃，这个上线时间，哦不是周三，我们改到周四下午三点。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-MIC-04"],
        notes="Spoken Mandarin disfluency with mid-sentence self-correction from Wednesday to Thursday 3 PM.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "呃，这个上线时间，哦不是周三，我们改到周四下午三点。"),
            pad_samples=1200,
        ),
    )

    # 22. Negation and polarity nuance
    add_fixture(
        fid="zh_negation_nuance",
        filename="22_zh_negation_nuance.wav",
        category="meeting_polarity",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-YunxiNeural",
        text="我不是反对上线，只是担心灰度比例太高，建议先放百分之五。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-MIC-05"],
        notes="Negation and concession nuance verifying polarity is never inverted.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "我不是反对上线，只是担心灰度比例太高，建议先放百分之五。"),
            pad_samples=1200,
        ),
    )

    # 23. Fast-pace summary (+40% speech rate)
    add_fixture(
        fid="zh_fast_pace_summary",
        filename="23_zh_fast_pace_summary.wav",
        category="meeting_fast_pace",
        tts_model="edge-tts (Azure Neural TTS, rate=+40%)",
        voice="zh-CN-XiaoxiaoNeural",
        text="总结一下，后端今天修完超时缺陷，前端明早回归验证，下午三点全量发布。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-MIC-06"],
        notes="Rapid-fire meeting wrap-up at +40% speaking rate verifying complete tail translation.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16(
                "zh-CN-XiaoxiaoNeural",
                "总结一下，后端今天修完超时缺陷，前端明早回归验证，下午三点全量发布。",
                rate="+40%",
            ),
            pad_samples=1200,
        ),
    )

    # 24. Numbers, currency, percentage, and date/time fidelity
    add_fixture(
        fid="zh_numbers_currency_time",
        filename="24_zh_numbers_currency_time.wav",
        category="meeting_domain_numbers",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-YunxiNeural",
        text="第三季度营收增长了百分之十二点五，大约三百八十万美元，十月十五号下午两点半对齐。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-DOM-01"],
        notes="Financial/schedule fidelity test covering Q3, 12.5%, 3.8M USD, Oct 15, and 2:30 PM.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16(
                "zh-CN-YunxiNeural",
                "第三季度营收增长了百分之十二点五，大约三百八十万美元，十月十五号下午两点半对齐。",
            ),
            pad_samples=1200,
        ),
    )

    # 25. Proper nouns, people, project codename, and cloud region
    add_fixture(
        fid="zh_proper_nouns_project",
        filename="25_zh_proper_nouns_project.wav",
        category="meeting_domain_entities",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-XiaoxiaoNeural",
        text="请 Alex 和王敏跟进 Project Apollo 在 AWS Tokyo 区的灰度发布。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-DOM-02"],
        notes="Proper noun preservation for Alex, Project Apollo, AWS, and Tokyo.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16(
                "zh-CN-XiaoxiaoNeural",
                "请 Alex 和王敏跟进 Project Apollo 在 AWS Tokyo 区的灰度发布。",
            ),
            pad_samples=1200,
        ),
    )

    # 26. High-density technical code-switching review
    add_fixture(
        fid="zh_dense_tech_codemix",
        filename="26_zh_dense_tech_codemix.wav",
        category="meeting_dense_codemix",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-YunxiNeural",
        text="把 K8s Pod 的 OOMKilled 问题建个 Jira ticket，PR 合到 main 分支后跑一次 regression。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-DOM-03", "F3-E11"],
        notes="High-density engineering code-mix verifying technical acronym preservation and zero CJK leakage.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16(
                "zh-CN-YunxiNeural",
                "把 K8s Pod 的 OOMKilled 问题建个 Jira ticket，PR 合到 main 分支后跑一次 regression。",
            ),
            pad_samples=1200,
        ),
    )

    # 27. Numbered 3-item action list
    add_fixture(
        fid="zh_numbered_action_items",
        filename="27_zh_numbered_action_items.wav",
        category="meeting_action_items",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="zh-CN-XiaoxiaoNeural",
        text="确认三件事：第一完成压测报告，第二补齐监控告警，第三周五前发邮件同步给客户。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-DOM-04"],
        notes="Three ordered meeting action items verifying complete list translation without dropping item 3.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16(
                "zh-CN-XiaoxiaoNeural",
                "确认三件事：第一完成压测报告，第二补齐监控告警，第三周五前发邮件同步给客户。",
            ),
            pad_samples=1200,
        ),
    )

    # 28. Full English meeting sentence -> Simplified Chinese
    add_fixture(
        fid="en_full_meeting_to_zh",
        filename="28_en_full_meeting_to_zh.wav",
        category="meeting_en_to_zh",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="en-US-GuyNeural",
        text="Let's freeze the API schema by Thursday and schedule a thirty minute security review next Monday morning.",
        source_lang="en-US",
        target_lang="zh-CN",
        expected_speech_confirmed=True,
        requirements=["MTG-LNG-01"],
        notes="Full English technical meeting sentence for EN->ZH-CN translation accuracy and CJK script purity.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16(
                "en-US-GuyNeural",
                "Let's freeze the API schema by Thursday and schedule a thirty minute security review next Monday morning.",
            ),
            pad_samples=1200,
        ),
    )

    # 29. French meeting utterance (auto-detect -> EN)
    add_fixture(
        fid="fr_meeting_update",
        filename="29_fr_meeting_update.wav",
        category="meeting_multilingual_eu",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="fr-FR-DeniseNeural",
        text="Bonjour à tous, nous devons valider le budget avant vendredi.",
        source_lang="fr-FR",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-LNG-04", "F2-AC2"],
        notes="French meeting utterance verifying auto source-language detection to English.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("fr-FR-DeniseNeural", "Bonjour à tous, nous devons valider le budget avant vendredi."),
            pad_samples=1200,
        ),
    )

    # 30. German meeting utterance (auto-detect -> EN)
    add_fixture(
        fid="de_meeting_update",
        filename="30_de_meeting_update.wav",
        category="meeting_multilingual_eu",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="de-DE-KatjaNeural",
        text="Wir können das Meeting morgen um zehn Uhr starten.",
        source_lang="de-DE",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-LNG-04", "F2-AC2"],
        notes="German meeting scheduling utterance verifying auto source-language detection to English.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("de-DE-KatjaNeural", "Wir können das Meeting morgen um zehn Uhr starten."),
            pad_samples=1200,
        ),
    )

    # 31. Spanish meeting utterance (auto-detect -> EN)
    add_fixture(
        fid="es_meeting_update",
        filename="31_es_meeting_update.wav",
        category="meeting_multilingual_eu",
        tts_model="edge-tts (Azure Neural TTS)",
        voice="es-ES-ElviraNeural",
        text="Gracias por venir, revisemos el plan de lanzamiento hoy.",
        source_lang="es-ES",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-LNG-04", "F2-AC2"],
        notes="Spanish meeting utterance verifying auto source-language detection to English.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("es-ES-ElviraNeural", "Gracias por venir, revisemos el plan de lanzamiento hoy."),
            pad_samples=1200,
        ),
    )

    # 32. Indian English accent meeting sentence -> ZH-CN
    add_fixture(
        fid="en_in_accent_meeting",
        filename="32_en_in_accent_meeting.wav",
        category="meeting_accent",
        tts_model="edge-tts (Azure Neural TTS, en-IN)",
        voice="en-IN-NeerjaNeural",
        text="Please deploy the hotfix to staging first and confirm the latency metrics.",
        source_lang="en-IN",
        target_lang="zh-CN",
        expected_speech_confirmed=True,
        requirements=["MTG-LNG-05"],
        notes="Indian English accented meeting request translated into Simplified Chinese.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16(
                "en-IN-NeerjaNeural",
                "Please deploy the hotfix to staging first and confirm the latency metrics.",
            ),
            pad_samples=1200,
        ),
    )

    # 33. Taiwan Mandarin regional vocabulary -> EN
    add_fixture(
        fid="zh_tw_meeting_brief",
        filename="33_zh_tw_meeting_brief.wav",
        category="meeting_regional_zh",
        tts_model="edge-tts (Azure Neural TTS, zh-TW)",
        voice="zh-TW-HsiaoChenNeural",
        text="這份簡報的專案進度我們明天再跟客戶確認。",
        source_lang="zh-TW",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-LNG-06"],
        notes="Taiwan Mandarin meeting utterance with regional vocabulary (簡報/專案).",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-TW-HsiaoChenNeural", "這份簡報的專案進度我們明天再跟客戶確認。"),
            pad_samples=1200,
        ),
    )

    # 34. Cantonese meeting utterance -> EN
    add_fixture(
        fid="yue_cantonese_meeting",
        filename="34_yue_cantonese_meeting.wav",
        category="meeting_regional_zh",
        tts_model="edge-tts (Azure Neural TTS, zh-HK Cantonese)",
        voice="zh-HK-HiuMaanNeural",
        text="大家今日辛苦晒，我哋聽朝十點再開會跟進。",
        source_lang="yue",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-LNG-06"],
        notes="Hong Kong Cantonese meeting wrap-up scheduling a 10 AM follow-up tomorrow.",
        sample_rate=16_000,
        channels=1,
        build_samples=lambda: trim_silence(
            synthesize_tts_pcm16("zh-HK-HiuMaanNeural", "大家今日辛苦晒，我哋聽朝十點再開會跟進。"),
            pad_samples=1200,
        ),
    )

    # 35. Speech overlaid with mechanical keyboard typing clicks
    def build_s35() -> list[int]:
        speech = trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "我把接口文档链接发到聊天框里了，大家可以直接看。"),
            pad_samples=1200,
        )
        return overlay_keyboard_typing(speech, 16_000)

    add_fixture(
        fid="zh_keyboard_typing_overlay",
        filename="35_zh_keyboard_typing_overlay.wav",
        category="meeting_acoustic_keyboard",
        tts_model="edge-tts (Azure Neural TTS) + mechanical keyclicks overlay",
        voice="zh-CN-XiaoxiaoNeural",
        text="我把接口文档链接发到聊天框里了，大家可以直接看。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-ACO-01"],
        notes="Mandarin meeting speech overlaid with periodic mechanical keyboard typing transients.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s35,
    )

    # 36. Low-gain far-field quiet speech (attenuated to ~0.22x, ch0_rms ~0.018 > 0.008)
    def build_s36() -> list[int]:
        raw = trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "请问现在能听清楚我说话吗？"),
            pad_samples=800,
        )
        quiet = scale_samples(raw, 0.24)
        floor = deterministic_ambient_noise(16_000, (len(quiet) * 1000) // 16_000 + 1, amp=0.001)
        return mix_samples(quiet, floor[: len(quiet)])

    add_fixture(
        fid="zh_low_gain_far_field",
        filename="36_zh_low_gain_far_field.wav",
        category="meeting_acoustic_low_gain",
        tts_model="edge-tts (Azure Neural TTS) + -12.4dB far-field attenuation",
        voice="zh-CN-YunxiNeural",
        text="请问现在能听清楚我说话吗？",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-ACO-03"],
        notes="Attenuated far-field / low-gain mic speech testing onset gate sensitivity and ASR robustness.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s36,
    )

    # 37. Near-field hot mic with soft/hard clipping
    def build_s37() -> list[int]:
        raw = trim_silence(
            synthesize_tts_pcm16("zh-CN-XiaoxiaoNeural", "这个线上故障必须马上回滚！"),
            pad_samples=800,
        )
        return scale_samples(raw, 2.5)

    add_fixture(
        fid="zh_near_field_hot_clipping",
        filename="37_zh_near_field_hot_clipping.wav",
        category="meeting_acoustic_clipping",
        tts_model="edge-tts (Azure Neural TTS) + 2.5x clipped gain",
        voice="zh-CN-XiaoxiaoNeural",
        text="这个线上故障必须马上回滚！",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-ACO-04"],
        notes="Near-field loud urgent utterance clipped at 0 dBFS to verify resampler and model stability.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s37,
    )

    # 38. Steady HVAC background noise + Mandarin speech (~10 dB SNR)
    def build_s38() -> list[int]:
        speech = trim_silence(
            synthesize_tts_pcm16("zh-CN-YunxiNeural", "后端扩容已经完成了，当前负载很平稳。"),
            pad_samples=800,
        )
        lead_ms = 900
        lead_n = (16_000 * lead_ms) // 1000
        total_ms = ((lead_n + len(speech)) * 1000) // 16_000 + 20
        hvac = deterministic_hvac_noise(16_000, total_ms, amp=0.011)[: lead_n + len(speech)]
        padded_speech = [0] * lead_n + speech
        return mix_samples(hvac, padded_speech)

    add_fixture(
        fid="zh_steady_ac_hvac_noise",
        filename="38_zh_steady_ac_hvac_noise.wav",
        category="meeting_acoustic_hvac",
        tts_model="edge-tts (Azure Neural TTS) + 900ms steady HVAC noise floor",
        voice="zh-CN-YunxiNeural",
        text="后端扩容已经完成了，当前负载很平稳。",
        source_lang="zh-CN",
        target_lang="en",
        expected_speech_confirmed=True,
        requirements=["MTG-ACO-05"],
        notes="900 ms steady room HVAC noise establishing noise floor followed by speech mixed over continuous HVAC hum.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s38,
    )

    # 39. Negative control: 1.2 s room floor with 3 mechanical keyclicks/mouse clicks (no speech)
    def build_s39() -> list[int]:
        base = deterministic_ambient_noise(16_000, 1200, amp=0.0012)
        for t_ms in (180, 520, 890):
            base = inject_keyclick(base, 16_000, at_ms=t_ms, peak=0.40)
        return base

    add_fixture(
        fid="edge_multi_keyclicks_no_speech",
        filename="39_edge_multi_keyclicks_no_speech.wav",
        category="negative_silent_discard",
        tts_model="synthetic acoustic edge fixture (3 clicks)",
        voice="none",
        text="",
        source_lang="none",
        target_lang="en",
        expected_speech_confirmed=False,
        requirements=["MTG-ACO-02", "MTG-SAF-04", "TR23"],
        notes="Negative control: 1.2 s quiet room floor with 3 sharp mechanical clicks at 180/520/890 ms. Must be silently discarded with 0 uplink audio and 0 billing.",
        sample_rate=16_000,
        channels=1,
        build_samples=build_s39,
    )

    manifest = {
        "schema_version": 1,
        "generator": "tests/generate-tts-fixtures.py",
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
