use std::io::{self, IsTerminal, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;

use sonlo_runtime::SessionCommand;

#[cfg(unix)]
pub struct RawTermGuard {
    fd: libc::c_int,
    orig: libc::termios,
    active: bool,
}

#[cfg(unix)]
impl RawTermGuard {
    pub fn enable_if_tty() -> Self {
        let fd = libc::STDIN_FILENO;
        if !io::stdin().is_terminal() {
            return Self {
                fd,
                // SAFETY: `libc::termios` is a plain C struct; zero-initialization is valid
                // and `orig` is never read when `active == false`.
                orig: unsafe { std::mem::zeroed() },
                active: false,
            };
        }
        // SAFETY: `fd` is `STDIN_FILENO` verified to be a TTY; `orig` and `raw` are valid
        // stack-allocated `libc::termios` structs passed by pointer to POSIX `tcgetattr`/`tcsetattr`.
        unsafe {
            let mut orig: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, std::ptr::from_mut(&mut orig)) != 0 {
                return Self {
                    fd,
                    orig,
                    active: false,
                };
            }
            let mut raw = orig;
            raw.c_lflag &= !(libc::ICANON | libc::ECHO);
            raw.c_cc[libc::VMIN] = 0;
            raw.c_cc[libc::VTIME] = 1; // 100 ms read poll timeout
            if libc::tcsetattr(fd, libc::TCSANOW, std::ptr::from_ref(&raw)) != 0 {
                return Self {
                    fd,
                    orig,
                    active: false,
                };
            }
            Self {
                fd,
                orig,
                active: true,
            }
        }
    }

    pub fn restore(guard: Self) {
        drop(guard);
    }
}

#[cfg(unix)]
impl Drop for RawTermGuard {
    fn drop(&mut self) {
        if self.active {
            // SAFETY: `self.orig` was populated by a successful `tcgetattr` on `self.fd`.
            unsafe {
                let _ = libc::tcsetattr(self.fd, libc::TCSANOW, std::ptr::from_ref(&self.orig));
            }
        }
    }
}

/// Non-Unix no-op raw-terminal guard.
#[cfg(not(unix))]
pub struct RawTermGuard;

#[cfg(not(unix))]
impl RawTermGuard {
    pub fn enable_if_tty() -> Self {
        Self
    }

    pub fn restore(_guard: Self) {}
}

/// Registers POSIX signal handlers (`SIGUSR1`, `SIGUSR2`, `SIGHUP`, `SIGALRM`, `SIGTERM`, `SIGINT`)
/// and forwards them into the runtime session command channel.
#[cfg(unix)]
pub fn spawn_signal_forwarder(tx_cmd: mpsc::Sender<SessionCommand>) {
    let timed = sonlo_runtime::ptt_timing_enabled();
    let mut s_usr1 =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1()).ok();
    let mut s_usr2 =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined2()).ok();
    let mut s_hup = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()).ok();
    let mut s_alrm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::alarm()).ok();
    let mut s_term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
    let mut s_int = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).ok();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = async { if let Some(ref mut s) = s_usr1 { s.recv().await } else { std::future::pending().await } } => {
                    let down = if timed {
                        SessionCommand::SignalDown(std::time::Instant::now())
                    } else {
                        SessionCommand::PttDown
                    };
                    let _ = tx_cmd.send(down).await;
                }
                _ = async { if let Some(ref mut s) = s_usr2 { s.recv().await } else { std::future::pending().await } } => {
                    let _ = tx_cmd.send(SessionCommand::PttUp).await;
                }
                _ = async { if let Some(ref mut s) = s_hup { s.recv().await } else { std::future::pending().await } } => {
                    let _ = tx_cmd.send(SessionCommand::ScreenLock).await;
                }
                _ = async { if let Some(ref mut s) = s_alrm { s.recv().await } else { std::future::pending().await } } => {
                    let _ = tx_cmd.send(SessionCommand::CycleLanguage).await;
                }
                _ = async { if let Some(ref mut s) = s_term { s.recv().await } else { std::future::pending().await } } => {
                    let _ = tx_cmd.send(SessionCommand::Stop).await;
                    break;
                }
                _ = async { if let Some(ref mut s) = s_int { s.recv().await } else { std::future::pending().await } } => {
                    let _ = tx_cmd.send(SessionCommand::Stop).await;
                    break;
                }
            }
        }
    });
}

/// Registers portable Ctrl+C handling on non-Unix platforms.
#[cfg(not(unix))]
pub fn spawn_signal_forwarder(tx_cmd: mpsc::Sender<SessionCommand>) {
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            let _ = tx_cmd.send(SessionCommand::Stop).await;
        }
    });
}

/// Spawns a portable background stdin reader when stdin is attached to an interactive terminal.
pub fn spawn_tty_keyboard_reader(tx_cmd: mpsc::Sender<SessionCommand>, stop_flag: Arc<AtomicBool>) {
    if !io::stdin().is_terminal() {
        return;
    }

    let timed = sonlo_runtime::ptt_timing_enabled();
    std::thread::spawn(move || {
        let mut stdin = io::stdin();
        let mut byte = [0u8; 1];
        while !stop_flag.load(Ordering::Relaxed) {
            match stdin.read(&mut byte) {
                Ok(1) => match byte[0] {
                    b' ' => {
                        let key = if timed {
                            SessionCommand::SpaceAt(std::time::Instant::now())
                        } else {
                            SessionCommand::SpaceKeyEvent
                        };
                        let _ = tx_cmd.blocking_send(key);
                    }
                    b'm' | b'M' => {
                        let _ = tx_cmd.blocking_send(SessionCommand::ToggleInputMode);
                    }
                    b'l' | b'L' => {
                        let _ = tx_cmd.blocking_send(SessionCommand::CycleLanguage);
                    }
                    b'x' | b'X' => {
                        let _ = tx_cmd.blocking_send(SessionCommand::ScreenLock);
                    }
                    b'q' | b'Q' | 0x03 | 0x04 => {
                        let _ = tx_cmd.blocking_send(SessionCommand::Stop);
                        break;
                    }
                    _ => {}
                },
                Ok(_) => {}
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    });
}

#[cfg(unix)]
pub fn signal_controls_hint(pid: u32) -> String {
    format!(
        "  Unix 信号     : kill -USR1 {pid} (按下说话) | kill -USR2 {pid} (松开结束) | kill -HUP {pid} (模拟锁屏) | kill -ALRM {pid} (切换语言) | Ctrl+C 退出"
    )
}

#[cfg(not(unix))]
pub fn signal_controls_hint(pid: u32) -> String {
    format!("  系统信号      : PID={pid} | Ctrl+C 安全退出会话")
}
