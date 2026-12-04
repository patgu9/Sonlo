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
    if buf.len() < 12 || &buf[0..4] != b"RIFF" || &buf[8..12] != b"WAVE" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a valid RIFF/WAVE file",
        ));
    }

    let mut pos = 12usize;
    let mut saw_fmt = false;
    let mut format_tag = 0u16;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits_per_sample = 0u16;
    let mut pcm_bytes: Option<&[u8]> = None;

    while let Some(header_end) = pos.checked_add(8) {
        if header_end > buf.len() {
            break;
        }
        let id = &buf[pos..pos + 4];
        let size =
            u32::from_le_bytes([buf[pos + 4], buf[pos + 5], buf[pos + 6], buf[pos + 7]]) as usize;
        let data_start = header_end;
        let Some(chunk_end) = data_start.checked_add(size) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WAV chunk size overflow",
            ));
        };
        if chunk_end > buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated WAV chunk",
            ));
        }

        if id == b"fmt " {
            if size < 16 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "WAV fmt chunk smaller than 16 bytes",
                ));
            }
            format_tag = u16::from_le_bytes([buf[data_start], buf[data_start + 1]]);
            channels = u16::from_le_bytes([buf[data_start + 2], buf[data_start + 3]]);
            sample_rate = u32::from_le_bytes([
                buf[data_start + 4],
                buf[data_start + 5],
                buf[data_start + 6],
                buf[data_start + 7],
            ]);
            bits_per_sample = u16::from_le_bytes([buf[data_start + 14], buf[data_start + 15]]);
            saw_fmt = true;
        } else if id == b"data" && pcm_bytes.is_none() {
            pcm_bytes = Some(&buf[data_start..chunk_end]);
        }

        let pad = size % 2;
        let Some(next_pos) = chunk_end.checked_add(pad) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "WAV chunk offset overflow",
            ));
        };
        pos = next_pos;
    }

    if !saw_fmt {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "WAV missing fmt chunk",
        ));
    }
    if format_tag != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("expected PCM format tag 1, got {format_tag}"),
        ));
    }
    if channels == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "WAV channels must be > 0",
        ));
    }
    if sample_rate == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "WAV sample_rate must be > 0",
        ));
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
    let ch = channels as usize;
    let mono = if ch == 1 {
        all
    } else {
        all.chunks_exact(ch).map(|frame| frame[0]).collect()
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

    /// [TC-AUD-024] [WAV Codec]
    #[test]
    fn wav_reader_handles_data_before_fmt_and_rejects_non_pcm_or_malformed_chunks() {
        let dir = TempDirGuard(
            std::env::temp_dir().join(format!("sonlo_wav_reg_l0_{}", std::process::id())),
        );
        let _ = std::fs::create_dir_all(&dir.0);

        // 1. `data` chunk appearing BEFORE `fmt ` chunk (stereo, ch0 extraction via chunks_exact)
        let mut data_first = Vec::new();
        let pcm_samples: [i16; 4] = [1000, -9999, 2000, -8888]; // 2 stereo frames -> ch0 = [1000, 2000]
        let data_bytes = (pcm_samples.len() * 2) as u32;
        data_first.extend_from_slice(b"RIFF");
        data_first.extend_from_slice(&(4 + (8 + data_bytes) + (8 + 16)).to_le_bytes());
        data_first.extend_from_slice(b"WAVE");
        data_first.extend_from_slice(b"data");
        data_first.extend_from_slice(&data_bytes.to_le_bytes());
        for s in pcm_samples {
            data_first.extend_from_slice(&s.to_le_bytes());
        }
        data_first.extend_from_slice(b"fmt ");
        data_first.extend_from_slice(&16u32.to_le_bytes());
        data_first.extend_from_slice(&1u16.to_le_bytes()); // PCM
        data_first.extend_from_slice(&2u16.to_le_bytes()); // stereo
        data_first.extend_from_slice(&48_000u32.to_le_bytes());
        data_first.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        data_first.extend_from_slice(&4u16.to_le_bytes());
        data_first.extend_from_slice(&16u16.to_le_bytes());

        let data_first_path = dir.0.join("data_before_fmt.wav");
        std::fs::write(&data_first_path, &data_first).unwrap();
        let (sr, mono) = read_pcm16_wav(&data_first_path).expect("data-before-fmt must succeed");
        assert_eq!(sr, 48_000);
        assert_eq!(mono, vec![1000, 2000]);

        // 2. Non-PCM format tag (wFormatTag = 3 = IEEE float) must be rejected
        let mut non_pcm = data_first.clone();
        let fmt_offset = 12 + 8 + data_bytes as usize;
        non_pcm[fmt_offset + 8..fmt_offset + 10].copy_from_slice(&3u16.to_le_bytes());
        let non_pcm_path = dir.0.join("ieee_float.wav");
        std::fs::write(&non_pcm_path, &non_pcm).unwrap();
        assert_eq!(
            read_pcm16_wav(&non_pcm_path)
                .expect_err("non-PCM tag must fail")
                .kind(),
            io::ErrorKind::InvalidData
        );

        // 3. Missing `fmt ` chunk must be rejected
        let mut missing_fmt = Vec::new();
        missing_fmt.extend_from_slice(b"RIFF");
        missing_fmt.extend_from_slice(&20u32.to_le_bytes());
        missing_fmt.extend_from_slice(b"WAVE");
        missing_fmt.extend_from_slice(b"data");
        missing_fmt.extend_from_slice(&4u32.to_le_bytes());
        missing_fmt.extend_from_slice(&[0u8; 4]);
        let missing_fmt_path = dir.0.join("missing_fmt.wav");
        std::fs::write(&missing_fmt_path, &missing_fmt).unwrap();
        assert_eq!(
            read_pcm16_wav(&missing_fmt_path)
                .expect_err("missing fmt chunk must fail")
                .kind(),
            io::ErrorKind::InvalidData
        );

        // 4. Zero channels or zero sample_rate must be rejected
        let mut zero_ch = data_first.clone();
        zero_ch[fmt_offset + 10..fmt_offset + 12].copy_from_slice(&0u16.to_le_bytes());
        let zero_ch_path = dir.0.join("zero_ch.wav");
        std::fs::write(&zero_ch_path, &zero_ch).unwrap();
        assert_eq!(
            read_pcm16_wav(&zero_ch_path)
                .expect_err("zero channels must fail")
                .kind(),
            io::ErrorKind::InvalidData
        );

        // 5. Huge overflowing chunk size must fail safely without panic
        let mut overflow_chunk = Vec::new();
        overflow_chunk.extend_from_slice(b"RIFF");
        overflow_chunk.extend_from_slice(&16u32.to_le_bytes());
        overflow_chunk.extend_from_slice(b"WAVE");
        overflow_chunk.extend_from_slice(b"JUNK");
        overflow_chunk.extend_from_slice(&u32::MAX.to_le_bytes());
        let overflow_path = dir.0.join("overflow_chunk.wav");
        std::fs::write(&overflow_path, &overflow_chunk).unwrap();
        assert_eq!(
            read_pcm16_wav(&overflow_path)
                .expect_err("overflow chunk must fail")
                .kind(),
            io::ErrorKind::InvalidData
        );
    }
}
