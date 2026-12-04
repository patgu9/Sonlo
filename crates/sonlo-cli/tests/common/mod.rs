#![allow(dead_code)]

pub mod evaluators;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII temporary directory guard that cleans up automatically even when a test panics.
pub struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    pub fn new(tag: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("sonlo_test_{}_{}_{}", std::process::id(), seq, tag));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("canonicalize workspace root")
}

pub fn tts_fixture(name: &str) -> PathBuf {
    let p = workspace_root().join("tests/fixtures/tts").join(name);
    assert!(
        p.exists(),
        "missing TTS fixture {} (run python3 tests/generate-tts-fixtures.py)",
        p.display()
    );
    p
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

const PROVIDER_ENV_VARS: &[&str] = &[
    "SONLO_AI_PROVIDER",
    "SONLO_AI_MODEL",
    "SONLO_AI_ENDPOINT",
    "SONLO_AI_SOURCE_LANG",
    "SONLO_AI_TARGET_LANG",
    "GEMINI_API_KEY",
    "SONLO_GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "OPENAI_API_KEY",
    "SONLO_OPENAI_API_KEY",
];

fn apply_offline_env_isolation(cmd: &mut Command) {
    for key in PROVIDER_ENV_VARS {
        cmd.env_remove(key);
    }
}

pub fn run_cli_raw<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Output {
    let bin = env!("CARGO_BIN_EXE_sonlo-cli");
    let mut cmd = Command::new(bin);
    cmd.args(args);
    apply_offline_env_isolation(&mut cmd);
    cmd.output().expect("execute sonlo-cli")
}

pub fn run_cli_json<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(args: &[S]) -> serde_json::Value {
    let out = run_cli_raw(args);
    assert!(
        out.status.success(),
        "sonlo-cli {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");
    serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("invalid JSON stdout for {args:?}: {e}\n{stdout}"))
}

pub fn run_cli_json_live<S: AsRef<std::ffi::OsStr> + std::fmt::Debug>(
    args: &[S],
) -> serde_json::Value {
    let bin = env!("CARGO_BIN_EXE_sonlo-cli");
    let out = Command::new(bin)
        .args(args)
        .output()
        .expect("execute live sonlo-cli");
    assert!(
        out.status.success(),
        "live sonlo-cli {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");
    serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("invalid JSON stdout for {args:?}: {e}\n{stdout}"))
}

pub fn live_env_file() -> Option<PathBuf> {
    let p = workspace_root().join(".env");
    p.is_file().then_some(p)
}

pub fn require_live_gemini_credentials() -> Option<PathBuf> {
    let env_file = live_env_file();
    sonlo_ai::resolve_provider_api_key(
        sonlo_ai::AiProviderKind::GeminiLive,
        None,
        env_file.as_deref(),
        false,
    )
    .expect("live tests require GEMINI_API_KEY / SONLO_GEMINI_API_KEY in env or workspace .env");
    env_file
}

/// Spawns `sonlo-cli ptt` with offline env isolation, waits for `已就绪（静音）` on stderr, then
/// drives one or more PTT hold/release turns via `SIGUSR1` / `SIGUSR2`.
#[cfg(unix)]
pub fn run_ptt_signal_turns(
    args: &[String],
    hold_ms_per_turn: &[u64],
    inter_turn_gap_ms: u64,
) -> (serde_json::Value, String) {
    run_ptt_signal_turns_inner(args, hold_ms_per_turn, inter_turn_gap_ms, true)
}

/// Live-suite variant of [`run_ptt_signal_turns`] that preserves host provider env vars.
#[cfg(unix)]
pub fn run_ptt_signal_turns_live(
    args: &[String],
    hold_ms_per_turn: &[u64],
    inter_turn_gap_ms: u64,
) -> (serde_json::Value, String) {
    run_ptt_signal_turns_inner(args, hold_ms_per_turn, inter_turn_gap_ms, false)
}

#[cfg(unix)]
fn run_ptt_signal_turns_inner(
    args: &[String],
    hold_ms_per_turn: &[u64],
    inter_turn_gap_ms: u64,
    strip_env: bool,
) -> (serde_json::Value, String) {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::Duration;

    let bin = env!("CARGO_BIN_EXE_sonlo-cli");
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if strip_env {
        apply_offline_env_isolation(&mut cmd);
    }
    let mut child = cmd.spawn().expect("spawn sonlo-cli ptt");

    let pid = child.id() as libc::pid_t;
    let holds = hold_ms_per_turn.to_vec();
    let stderr = child.stderr.take().expect("stderr pipe");
    let stderr_handle = std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        let mut triggered = false;
        let mut log_all = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            log_all.push_str(&line);
            if !triggered && line.contains("已就绪（静音）") {
                triggered = true;
                for (idx, &hold_ms) in holds.iter().enumerate() {
                    if idx > 0 && inter_turn_gap_ms > 0 {
                        std::thread::sleep(Duration::from_millis(inter_turn_gap_ms));
                    }
                    // SAFETY: `pid` is the live child process spawned above; sending POSIX `SIGUSR1`
                    // drives PTT press in the test harness.
                    unsafe {
                        libc::kill(pid, libc::SIGUSR1);
                    }
                    std::thread::sleep(Duration::from_millis(hold_ms));
                    // SAFETY: `pid` is the live child process spawned above; sending POSIX `SIGUSR2`
                    // drives PTT release in the test harness.
                    unsafe {
                        libc::kill(pid, libc::SIGUSR2);
                    }
                }
            }
            line.clear();
        }
        log_all
    });

    let out = child.wait_with_output().expect("wait for sonlo-cli ptt");
    let stderr_log = stderr_handle.join().unwrap_or_default();
    assert!(
        out.status.success(),
        "sonlo-cli ptt {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        stderr_log
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON report from ptt: {e}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            stderr_log
        )
    });
    (report, stderr_log)
}
