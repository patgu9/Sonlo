#![allow(dead_code)]

use std::collections::HashSet;
use std::path::Path;

use sonlo_audio::wav::read_pcm16_wav;

/// Maps common Traditional Chinese characters seen in Gemini Live ASR transcripts to their
/// Simplified equivalents so acoustically identical Mandarin transcriptions score fairly.
pub fn trad_to_simp_char(c: char) -> char {
    match c {
        '們' => '们',
        '發' => '发',
        '佈' => '布',
        '時' => '时',
        '間' => '间',
        '週' => '周',
        '這' => '这',
        '個' => '个',
        '請' => '请',
        '頁' => '页',
        '架' => '架',
        '構' => '构',
        '圖' => '图',
        '風' => '风',
        '險' => '险',
        '塊' => '块',
        '需' => '需',
        '核' => '核',
        '對' => '对',
        '滾' => '滚',
        '方' => '方',
        '案' => '案',
        '資' => '资',
        '訊' => '讯',
        '與' => '与',
        '為' => '为',
        '來' => '来',
        '會' => '会',
        '議' => '议',
        '點' => '点',
        '開' => '开',
        '過' => '过',
        '進' => '进',
        '還' => '还',
        '沒' => '没',
        '說' => '说',
        '話' => '话',
        '語' => '语',
        '譯' => '译',
        '音' => '音',
        '問' => '问',
        '題' => '题',
        '確' => '确',
        '認' => '认',
        '定' => '定',
        '實' => '实',
        '際' => '际',
        '測' => '测',
        '試' => '试',
        '檢' => '检',
        '查' => '查',
        '排' => '排',
        '統' => '统',
        '計' => '计',
        '號' => '号',
        '當' => '当',
        '後' => '后',
        '裏' | '裡' => '里',
        '麼' => '么',
        '樣' => '样',
        '關' => '关',
        '係' => '系',
        '電' => '电',
        '腦' => '脑',
        '網' => '网',
        '絡' => '络',
        '連' => '连',
        '線' => '线',
        '斷' => '断',
        '聲' => '声',
        '聽' => '听',
        '見' => '见',
        '讓' => '让',
        '給' => '给',
        '從' => '从',
        '該' => '该',
        '應' => '应',
        '經' => '经',
        '總' => '总',
        '結' => '结',
        '果' => '果',
        '並' => '并',
        '無' => '无',
        '錯' => '错',
        '誤' => '误',
        '寫' => '写',
        '讀' => '读',
        '邊' => '边',
        '頭' => '头',
        '現' => '现',
        '體' => '体',
        '驗' => '验',
        '處' => '处',
        '理' => '理',
        '備' => '备',
        '份' => '份',
        '復' => '复',
        '雜' => '杂',
        '簡' => '简',
        '單' => '单',
        '長' => '长',
        '短' => '短',
        '輕' => '轻',
        '重' => '重',
        '轉' => '转',
        '換' => '换',
        '顯' => '显',
        '示' => '示',
        '錄' => '录',
        '製' => '制',
        '設' => '设',
        '置' => '置',
        '選' => '选',
        '擇' => '择',
        '項' => '项',
        '鍵' => '键',
        '盤' => '盘',
        '鎖' => '锁',
        '屏' => '屏',
        '靜' => '静',
        '響' => '响',
        '遲' => '迟',
        '延' => '延',
        '較' => '较',
        '優' => '优',
        '化' => '化',
        '標' => '标',
        '準' => '准',
        '節' => '节',
        '約' => '约',
        '費' => '费',
        '額' => '额',
        '數' => '数',
        '據' => '据',
        '庫' => '库',
        '檔' => '档',
        '料' => '料',
        '共' => '共',
        '享' => '享',
        other => other,
    }
}

fn is_cjk_ideograph(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

fn is_kana(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF)
}

fn is_hangul(c: char) -> bool {
    matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF)
}

fn normalize_for_char_recall(text: &str) -> Vec<char> {
    text.chars()
        .map(trad_to_simp_char)
        .filter(|c| c.is_alphanumeric() || is_cjk_ideograph(*c) || is_kana(*c) || is_hangul(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

fn normalize_latin_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '\'' {
            cur.push(c.to_ascii_lowercase());
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Computes normalized Longest Common Subsequence (LCS) recall of `reference` inside `hypothesis`.
pub fn normalized_char_lcs_recall(reference: &str, hypothesis: &str) -> f32 {
    let r = normalize_for_char_recall(reference);
    let h = normalize_for_char_recall(hypothesis);
    if r.is_empty() {
        return 1.0;
    }
    if h.is_empty() {
        return 0.0;
    }
    let m = r.len();
    let n = h.len();
    let mut prev = vec![0usize; n + 1];
    let mut curr = vec![0usize; n + 1];
    for i in 1..=m {
        for j in 1..=n {
            if r[i - 1] == h[j - 1] {
                curr[j] = prev[j - 1] + 1;
            } else {
                curr[j] = prev[j].max(curr[j - 1]);
            }
        }
        std::mem::swap(&mut prev, &mut curr);
        curr.fill(0);
    }
    prev[n] as f32 / m as f32
}

/// Computes English word recall of `reference` in `hypothesis` (`0.0..=1.0`).
pub fn english_word_recall(reference: &str, hypothesis: &str) -> f32 {
    let r = normalize_latin_words(reference);
    let h: HashSet<String> = normalize_latin_words(hypothesis).into_iter().collect();
    if r.is_empty() {
        return 1.0;
    }
    let hits = r.iter().filter(|w| h.contains(*w)).count();
    hits as f32 / r.len() as f32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetScript {
    LatinEnglish,
    ChineseCjk,
    Japanese,
}

#[derive(Debug, Clone)]
pub struct ScriptPurityReport {
    pub target_chars: usize,
    pub cjk_chars: usize,
    pub kana_chars: usize,
    pub hangul_chars: usize,
    pub purity_ratio: f32,
}

pub fn evaluate_script_purity(text: &str, expected: TargetScript) -> ScriptPurityReport {
    let mut total = 0usize;
    let mut target = 0usize;
    let mut cjk = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;

    for c in text.chars() {
        let is_lat = c.is_ascii_alphabetic();
        let is_c = is_cjk_ideograph(c);
        let is_k = is_kana(c);
        let is_h = is_hangul(c);
        if is_c {
            cjk += 1;
        }
        if is_k {
            kana += 1;
        }
        if is_h {
            hangul += 1;
        }
        if is_lat || is_c || is_k || is_h {
            total += 1;
            let matches_target = match expected {
                TargetScript::LatinEnglish => is_lat,
                TargetScript::ChineseCjk => is_c,
                TargetScript::Japanese => is_k || is_c,
            };
            if matches_target {
                target += 1;
            }
        }
    }

    let purity_ratio = if total == 0 {
        0.0
    } else {
        target as f32 / total as f32
    };
    ScriptPurityReport {
        target_chars: target,
        cjk_chars: cjk,
        kana_chars: kana,
        hangul_chars: hangul,
        purity_ratio,
    }
}

/// Checks whether a translation satisfies every required semantic concept slot.
pub fn verify_semantic_slots(
    translation: &str,
    slots: &[(&str, &[&str])],
) -> Result<(), Vec<String>> {
    let norm_lower: String = translation
        .chars()
        .map(trad_to_simp_char)
        .flat_map(char::to_lowercase)
        .collect();

    let mut missing = Vec::new();
    for &(slot_name, synonyms) in slots {
        let matched = synonyms.iter().any(|syn| {
            let s: String = syn
                .chars()
                .map(trad_to_simp_char)
                .flat_map(char::to_lowercase)
                .collect();
            norm_lower.contains(&s)
        });
        if !matched {
            missing.push(format!("{slot_name} (expected any of {synonyms:?})"));
        }
    }

    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}

#[derive(Debug, Clone)]
pub struct DownlinkAudioQuality {
    pub sample_rate: u32,
    pub total_ms: u64,
    pub active_ms: u64,
    pub active_rms: f32,
    pub peak: f32,
    pub trailing_200ms_rms: f32,
}

/// Analyzes a 24 kHz mono PCM16 downlink WAV for audibility, speech duration, and clean ending.
pub fn analyze_downlink_wav(path: &Path) -> DownlinkAudioQuality {
    let (sr, samples) =
        read_pcm16_wav(path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let frame_len = ((sr as usize) * 20) / 1000;
    let mut active_frames = 0usize;
    let mut active_sq_sum = 0.0_f64;
    let mut active_sample_count = 0usize;
    let mut peak = 0.0_f32;

    for frame in samples.chunks(frame_len.max(1)) {
        let mut frame_sq = 0.0_f64;
        for &s in frame {
            let x = f32::from(s) / 32768.0;
            peak = peak.max(x.abs());
            frame_sq += f64::from(x) * f64::from(x);
        }
        let frame_rms = (frame_sq / frame.len() as f64).sqrt() as f32;
        if frame_rms > 0.008 {
            active_frames += 1;
            active_sq_sum += frame_sq;
            active_sample_count += frame.len();
        }
    }

    let tail_n = ((sr as usize) / 5).min(samples.len());
    let tail_slice = &samples[samples.len().saturating_sub(tail_n)..];
    let tail_sq: f64 = tail_slice
        .iter()
        .map(|&s| {
            let x = f64::from(s) / 32768.0;
            x * x
        })
        .sum();
    let trailing_200ms_rms = if tail_slice.is_empty() {
        0.0
    } else {
        (tail_sq / tail_slice.len() as f64).sqrt() as f32
    };

    DownlinkAudioQuality {
        sample_rate: sr,
        total_ms: (samples.len() as u64 * 1000) / u64::from(sr.max(1)),
        active_ms: (active_frames as u64) * 20,
        active_rms: if active_sample_count == 0 {
            0.0
        } else {
            (active_sq_sum / active_sample_count as f64).sqrt() as f32
        },
        peak,
        trailing_200ms_rms,
    }
}
