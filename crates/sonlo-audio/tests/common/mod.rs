#![allow(dead_code)]

use std::f32::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sonlo_audio::virtual_mic::pcm16_to_f32;
use sonlo_audio::wav::read_pcm16_wav;

pub const SR_16K: u32 = 16_000;

#[derive(Debug, Deserialize)]
pub struct FixtureManifest {
    pub schema_version: u32,
    pub fixture_count: usize,
    pub fixtures: Vec<FixtureEntry>,
}

#[derive(Debug, Deserialize)]
pub struct FixtureEntry {
    pub id: String,
    pub file: String,
    pub category: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub duration_ms: u64,
    pub expected_speech_confirmed: bool,
    pub ch0_rms: f32,
}

pub fn tts_fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/tts")
}

pub fn load_tts_manifest() -> FixtureManifest {
    let manifest_path = tts_fixtures_dir().join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", manifest_path.display()));
    serde_json::from_str(&raw).expect("valid TTS fixture manifest.json")
}

pub fn load_fixture_mono_f32(filename: &str) -> (u32, Vec<f32>) {
    let path = tts_fixtures_dir().join(filename);
    let (sr, pcm16) = read_pcm16_wav(&path)
        .unwrap_or_else(|e| panic!("failed to read WAV {}: {e}", path.display()));
    (sr, pcm16_to_f32(&pcm16))
}

pub fn read_interleaved_pcm16_wav(path: &Path) -> (u32, u16, Vec<i16>) {
    let buf = fs::read(path).expect("read WAV bytes");
    assert!(buf.len() >= 44 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WAVE");
    let mut pos = 12usize;
    let mut sr = 0u32;
    let mut channels = 1u16;
    let mut data: Option<&[u8]> = None;

    while pos + 8 <= buf.len() {
        let id = &buf[pos..pos + 4];
        let size =
            u32::from_le_bytes([buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]]) as usize;
        let start = pos + 8;
        let end = (start + size).min(buf.len());
        if id == b"fmt " && end - start >= 16 {
            channels = u16::from_le_bytes([buf[start + 2], buf[start + 3]]);
            sr = u32::from_le_bytes([
                buf[start + 4],
                buf[start + 5],
                buf[start + 6],
                buf[start + 7],
            ]);
        } else if id == b"data" {
            data = Some(&buf[start..end]);
            break;
        }
        pos = start + size + (size % 2);
    }

    let pcm: Vec<i16> = data
        .expect("WAV data chunk")
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    (sr, channels, pcm)
}

pub fn rms_f32(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

pub fn rms_i16(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples
        .iter()
        .map(|&s| {
            let x = f32::from(s) / 32768.0;
            x * x
        })
        .sum();
    (sum_sq / samples.len() as f32).sqrt()
}

pub fn silence_samples(sample_rate: u32, ms: u64) -> Vec<f32> {
    vec![0.0_f32; (u64::from(sample_rate) * ms / 1000) as usize]
}

pub fn ambient_noise(sample_rate: u32, ms: u64, amp: f32) -> Vec<f32> {
    let n = (u64::from(sample_rate) * ms / 1000) as usize;
    (0..n)
        .map(|i| {
            let x = ((i as f32 * 12.9898).sin() * 43_758.547).fract() * 2.0 - 1.0;
            x * amp
        })
        .collect()
}

pub fn voiced_tone(sample_rate: u32, ms: u64, freq_hz: f32, amp: f32) -> Vec<f32> {
    let n = (u64::from(sample_rate) * ms / 1000) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / sample_rate as f32;
            amp * (0.65 * (2.0 * PI * freq_hz * t).sin()
                + 0.25 * (2.0 * PI * freq_hz * 2.0 * t).sin()
                + 0.10 * (2.0 * PI * freq_hz * 3.0 * t).sin())
        })
        .collect()
}

pub fn keyclick_impulse(sample_rate: u32, total_ms: u64, click_at_ms: u64) -> Vec<f32> {
    let mut buf = ambient_noise(sample_rate, total_ms, 0.001);
    let idx = (u64::from(sample_rate) * click_at_ms / 1000) as usize;
    for k in 0..32 {
        if idx + k < buf.len() {
            let decay = 1.0 - (k as f32 / 32.0);
            buf[idx + k] = if k % 2 == 0 {
                0.45 * decay
            } else {
                -0.45 * decay
            };
        }
    }
    buf
}
