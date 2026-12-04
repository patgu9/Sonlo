//! Minimal dependency-free mono PCM16 WAV reader/writer for Phase 0 audio probes (`P0-1`, `P0-5`, `P0-6`).

use std::io::{self, Read, Write};
use std::path::Path;

pub fn write_pcm16_wav(
    path: impl AsRef<Path>,
    sample_rate: u32,
    samples: &[i16],
) -> io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * 2;
    let block_align: u16 = 2;

    f.write_all(b"RIFF")?;
    f.write_all(&riff_size.to_le_bytes())?;
    f.write_all(b"WAVE")?;
    f.write_all(b"fmt ")?;
    f.write_all(&16u32.to_le_bytes())?; // PCM fmt chunk size
    f.write_all(&1u16.to_le_bytes())?; // PCM format
    f.write_all(&1u16.to_le_bytes())?; // mono
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&byte_rate.to_le_bytes())?;
    f.write_all(&block_align.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?; // bits per sample
    f.write_all(b"data")?;
    f.write_all(&data_bytes.to_le_bytes())?;
    for &s in samples {
        f.write_all(&s.to_le_bytes())?;
    }
    Ok(())
}

pub fn read_pcm16_wav(path: impl AsRef<Path>) -> io::Result<(u32, Vec<i16>)> {
    let mut buf = Vec::new();
    std::fs::File::open(path)?.read_to_end(&mut buf)?;
    if buf.len() < 44 || &buf[0..4] != b"RIFF" || &buf[8..12] != b"WAVE" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a valid RIFF/WAVE file",
        ));
    }

    let mut pos = 12usize;
    let mut sample_rate = 16_000u32;
    let mut channels = 1u16;
    let mut bits_per_sample = 16u16;
    let mut pcm_bytes: Option<&[u8]> = None;

    while pos + 8 <= buf.len() {
        let id = &buf[pos..pos + 4];
        let size =
            u32::from_le_bytes([buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]]) as usize;
        let data_start = pos + 8;
        let data_end = (data_start + size).min(buf.len());

        if id == b"fmt " && data_end - data_start >= 16 {
            channels = u16::from_le_bytes([buf[data_start + 2], buf[data_start + 3]]);
            sample_rate = u32::from_le_bytes([
                buf[data_start + 4],
                buf[data_start + 5],
                buf[data_start + 6],
                buf[data_start + 7],
            ]);
            bits_per_sample = u16::from_le_bytes([buf[data_start + 14], buf[data_start + 15]]);
        } else if id == b"data" {
            pcm_bytes = Some(&buf[data_start..data_end]);
            break;
        }
        pos = data_start + size + (size % 2);
    }

    if bits_per_sample != 16 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("expected 16-bit PCM WAV, got {bits_per_sample}-bit"),
        ));
    }
    let raw = pcm_bytes
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "WAV missing data chunk"))?;

    let all: Vec<i16> = raw
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    let ch = (channels as usize).max(1);
    let mono = if ch == 1 {
        all
    } else {
        all.into_iter().step_by(ch).collect()
    };
    Ok((sample_rate, mono))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDirGuard(std::path::PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// [TC-AUD-001] [WAV Codec]
    #[test]
    fn wav_pcm16_roundtrip_and_invalid_header_or_bitdepth_errors() {
        let dir =
            TempDirGuard(std::env::temp_dir().join(format!("sonlo_wav_l0_{}", std::process::id())));
        let _ = std::fs::create_dir_all(&dir.0);

        let valid_path = dir.0.join("roundtrip.wav");
        let samples = vec![0_i16, 1234, -1234, i16::MAX, i16::MIN, 42];
        write_pcm16_wav(&valid_path, 24_000, &samples).expect("write valid wav");
        let (sr, decoded) = read_pcm16_wav(&valid_path).expect("read valid wav");
        assert_eq!(sr, 24_000);
        assert_eq!(decoded, samples);

        // Non-RIFF file -> InvalidData
        let bad_magic = dir.0.join("bad_magic.wav");
        std::fs::write(
            &bad_magic,
            b"NOT_A_WAV_FILE_PADDING_01234567890123456789012345",
        )
        .unwrap();
        let err = read_pcm16_wav(&bad_magic).expect_err("bad magic must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // Non-16-bit PCM (e.g., 24-bit) -> InvalidData
        let mut raw_24bit = std::fs::read(&valid_path).unwrap();
        raw_24bit[34..36].copy_from_slice(&24u16.to_le_bytes());
        let bad_bits = dir.0.join("bad_bits.wav");
        std::fs::write(&bad_bits, &raw_24bit).unwrap();
        let err = read_pcm16_wav(&bad_bits).expect_err("24-bit wav must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // Missing data chunk -> InvalidData
        let no_data = dir.0.join("no_data.wav");
        let mut header_only = raw_24bit[..36].to_vec();
        header_only[34..36].copy_from_slice(&16u16.to_le_bytes());
        header_only.extend_from_slice(b"JUNK\x04\x00\x00\x00\x00\x00\x00\x00");
        std::fs::write(&no_data, &header_only).unwrap();
        let err = read_pcm16_wav(&no_data).expect_err("missing data chunk must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
