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

/// Scripted action executed against a running `sonlo-cli ptt` process.
#[cfg(unix)]
#[derive(Debug, Clone)]
pub enum PttAction {
    /// Hold PTT (`SIGUSR1` -> sleep `hold_ms` -> `SIGUSR2`). When `wait_settled` is true,
    /// waits until the turn finishes draining (`尾音已完整排空`) before continuing.
    HoldTurn { hold_ms: u64, wait_settled: bool },
    /// Hold PTT and wait for onset gate silent discard (`未检测到有效人声`).
    HoldExpectDiscard { hold_ms: u64 },
    /// Hold PTT for `hold_ms`, then inject screen lock (`SIGHUP`) and wait for forced release.
    HoldThenScreenLock { hold_ms: u64 },
    /// Wait between actions (simulates meeting listening intervals or idle-refresh windows).
    SleepMs(u64),
    /// Send `SIGALRM` to cycle target language and wait for the new target language to be ready.
    CycleLanguage,
    /// Send `SIGTERM` to gracefully stop a session without `--auto-exit-after-turns`.
    Quit,
}

/// Offline-suite variant of [`run_ptt_script_live`] with full provider env-var isolation.
#[cfg(unix)]
pub fn run_ptt_script_offline(
    args: &[String],
    actions: &[PttAction],
) -> (serde_json::Value, String) {
    run_ptt_script_inner(args, actions, true)
}

/// Spawns `sonlo-cli ptt` in live mode (preserving host provider env vars), continuously drains
/// stderr on a dedicated thread (preventing pipe deadlock during long 10-minute marathons), and
/// executes `actions` deterministically against stderr state markers.
#[cfg(unix)]
pub fn run_ptt_script_live(args: &[String], actions: &[PttAction]) -> (serde_json::Value, String) {
    run_ptt_script_inner(args, actions, false)
}

#[cfg(unix)]
fn run_ptt_script_inner(
    args: &[String],
    actions: &[PttAction],
    strip_env: bool,
) -> (serde_json::Value, String) {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    struct ChildKillGuard(Option<std::process::Child>);
    impl Drop for ChildKillGuard {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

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
    let stderr = child.stderr.take().expect("stderr pipe");
    let mut child_guard = ChildKillGuard(Some(child));
    let shared = Arc::new((Mutex::new((Vec::<String>::new(), false)), Condvar::new()));
    let shared_reader = Arc::clone(&shared);

    let reader_handle = std::thread::spawn(move || {
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            let mut guard = shared_reader.0.lock().expect("stderr log mutex");
            guard.0.push(std::mem::take(&mut line));
            shared_reader.1.notify_all();
        }
        let mut guard = shared_reader.0.lock().expect("stderr log mutex");
        guard.1 = true;
        shared_reader.1.notify_all();
    });

    let count_matching = |needle: &str| -> usize {
        let guard = shared.0.lock().expect("stderr log mutex");
        guard.0.iter().filter(|l| l.contains(needle)).count()
    };

    let wait_for_count = |needle: &str, target_count: usize, timeout: Duration| -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = shared.0.lock().expect("stderr log mutex");
        loop {
            let cur = guard.0.iter().filter(|l| l.contains(needle)).count();
            if cur >= target_count {
                return true;
            }
            if guard.1 {
                return false;
            }
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (g, _) = shared
                .1
                .wait_timeout(guard, rem)
                .expect("stderr condvar wait");
            guard = g;
        }
    };

    assert!(
        wait_for_count("已就绪（静音）", 1, Duration::from_secs(30)),
        "timed out waiting for sonlo-cli ptt initial Ready state"
    );

    for action in actions {
        match *action {
            PttAction::HoldTurn {
                hold_ms,
                wait_settled,
            } => {
                let prev_settled = count_matching("尾音已完整排空");
                // SAFETY: `pid` is the live child process spawned above.
                unsafe {
                    libc::kill(pid, libc::SIGUSR1);
                }
                std::thread::sleep(Duration::from_millis(hold_ms));
                // SAFETY: `pid` is the live child process spawned above.
                unsafe {
                    libc::kill(pid, libc::SIGUSR2);
                }
                if wait_settled {
                    let wait_secs = (hold_ms / 1000).saturating_add(45);
                    assert!(
                        wait_for_count(
                            "尾音已完整排空",
                            prev_settled + 1,
                            Duration::from_secs(wait_secs)
                        ),
                        "timed out waiting for turn settlement after hold_ms={hold_ms}"
                    );
                }
            }
            PttAction::HoldExpectDiscard { hold_ms } => {
                let prev_discard = count_matching("未检测到有效人声");
                // SAFETY: `pid` is the live child process spawned above.
                unsafe {
                    libc::kill(pid, libc::SIGUSR1);
                }
                std::thread::sleep(Duration::from_millis(hold_ms));
                // SAFETY: `pid` is the live child process spawned above.
                unsafe {
                    libc::kill(pid, libc::SIGUSR2);
                }
                assert!(
                    wait_for_count(
                        "未检测到有效人声",
                        prev_discard + 1,
                        Duration::from_secs(15)
                    ),
                    "timed out waiting for silent discard marker after hold_ms={hold_ms}"
                );
            }
            PttAction::HoldThenScreenLock { hold_ms } => {
                let prev_lock = count_matching("模拟锁屏强制松键");
                // SAFETY: `pid` is the live child process spawned above.
                unsafe {
                    libc::kill(pid, libc::SIGUSR1);
                }
                std::thread::sleep(Duration::from_millis(hold_ms));
                // SAFETY: `pid` is the live child process spawned above.
                unsafe {
                    libc::kill(pid, libc::SIGHUP);
                }
                assert!(
                    wait_for_count("模拟锁屏强制松键", prev_lock + 1, Duration::from_secs(15)),
                    "timed out waiting for screen-lock abort marker"
                );
            }
            PttAction::SleepMs(ms) => {
                std::thread::sleep(Duration::from_millis(ms));
            }
            PttAction::CycleLanguage => {
                let prev_lang_ready = count_matching("已就绪，可立即按住空格说话");
                // SAFETY: `pid` is the live child process spawned above.
                unsafe {
                    libc::kill(pid, libc::SIGALRM);
                }
                assert!(
                    wait_for_count(
                        "已就绪，可立即按住空格说话",
                        prev_lang_ready + 1,
                        Duration::from_secs(25)
                    ),
                    "timed out waiting for dynamic target language switch"
                );
            }
            PttAction::Quit => {
                // SAFETY: `pid` is the live child process spawned above.
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
        }
    }

    let out = child_guard
        .0
        .take()
        .expect("child handle")
        .wait_with_output()
        .expect("wait for sonlo-cli ptt");
    let _ = reader_handle.join();
    let stderr_log = shared.0.lock().expect("stderr log mutex").0.concat();
    assert!(
        out.status.success(),
        "live scripted sonlo-cli ptt {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        stderr_log
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON report from scripted ptt: {e}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            stderr_log
        )
    });
    (report, stderr_log)
}
