use super::{Frame, FrameCodec, FrameKind, VerifiedRuntime, VerifiedRuntimeKind, WorkerFault};
use crate::voice_stage::CANCEL_GRACE;
use std::{
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, Command},
    sync::mpsc,
    task::JoinHandle,
    time::timeout,
};

/// Receive must be cancellation-safe across scheduler wakeups.
pub trait VoiceWorkerTransport: Send + 'static {
    fn send(&mut self, frame: &Frame) -> impl Future<Output = Result<(), WorkerFault>> + Send;
    fn recv(&mut self) -> impl Future<Output = Result<Frame, WorkerFault>> + Send;
    fn kill(&mut self) -> impl Future<Output = ()> + Send;
    fn wait(&mut self) -> impl Future<Output = ()> + Send {
        std::future::pending()
    }
}

pub struct SubprocessWorkerTransport {
    child: Child,
    stdin: ChildStdin,
    frames: mpsc::Receiver<Result<Frame, WorkerFault>>,
    reader: JoinHandle<()>,
    stderr: JoinHandle<()>,
}

impl Drop for SubprocessWorkerTransport {
    fn drop(&mut self) {
        self.reader.abort();
        self.stderr.abort();
    }
}

impl VoiceWorkerTransport for SubprocessWorkerTransport {
    async fn send(&mut self, frame: &Frame) -> Result<(), WorkerFault> {
        self.stdin
            .write_all(&frame.encode()?)
            .await
            .map_err(|_| WorkerFault::Exited)
    }
    async fn recv(&mut self) -> Result<Frame, WorkerFault> {
        self.frames.recv().await.ok_or(WorkerFault::Exited)?
    }
    async fn kill(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
    async fn wait(&mut self) {
        let _ = self.child.wait().await;
    }
}

pub struct WorkerSupervisor<T = SubprocessWorkerTransport> {
    pub(crate) transport: T,
}

fn bundled_coreml_helper() -> Result<PathBuf, WorkerFault> {
    let current = std::env::current_exe().map_err(|_| WorkerFault::Exited)?;
    let helper = current
        .parent()
        .ok_or(WorkerFault::Exited)?
        .join("sonlo-xvc");
    validate_helper_executable(&helper)?;
    verify_helper_code_signature(&helper)?;
    Ok(helper)
}

#[cfg(target_os = "macos")]
pub fn verify_helper_code_signature(helper: &Path) -> Result<(), WorkerFault> {
    let status = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(helper)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| WorkerFault::Exited)?;
    if !status.success() {
        return Err(WorkerFault::Exited);
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn verify_helper_code_signature(_helper: &Path) -> Result<(), WorkerFault> {
    Ok(())
}

fn validate_helper_executable(helper: &Path) -> Result<(), WorkerFault> {
    let meta = std::fs::symlink_metadata(helper).map_err(|_| WorkerFault::Exited)?;
    if meta.is_symlink() || !meta.is_file() {
        return Err(WorkerFault::Exited);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(WorkerFault::Exited);
        }
    }
    Ok(())
}

impl WorkerSupervisor {
    pub fn spawn(runtime: &VerifiedRuntime, extra_args: &[String]) -> Result<Self, WorkerFault> {
        let helper = match runtime.kind() {
            VerifiedRuntimeKind::Python => None,
            VerifiedRuntimeKind::CoreML => Some(bundled_coreml_helper()?),
        };
        Self::spawn_inner(runtime, extra_args, helper.as_deref())
    }

    pub fn spawn_coreml_with_helper(
        runtime: &VerifiedRuntime,
        helper: &Path,
        extra_args: &[String],
    ) -> Result<Self, WorkerFault> {
        if runtime.kind() != VerifiedRuntimeKind::CoreML {
            return Err(WorkerFault::Protocol);
        }
        validate_helper_executable(helper)?;
        Self::spawn_inner(runtime, extra_args, Some(helper))
    }

    fn spawn_inner(
        runtime: &VerifiedRuntime,
        extra_args: &[String],
        coreml_helper: Option<&Path>,
    ) -> Result<Self, WorkerFault> {
        #[cfg(test)]
        super::RUNTIME_ACCESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut command = match runtime.kind() {
            VerifiedRuntimeKind::Python => {
                let interpreter = runtime.interpreter().ok_or(WorkerFault::Exited)?;
                let entrypoint = runtime.entrypoint().ok_or(WorkerFault::Exited)?;
                let mut cmd = Command::new(interpreter);
                cmd.args(["-I", "-s", "-B"])
                    .arg(entrypoint)
                    .args(extra_args)
                    .current_dir(runtime.root())
                    .env_clear()
                    .env("PATH", "/usr/bin:/bin")
                    .env("TMPDIR", std::env::temp_dir())
                    .env("PYTHONNOUSERSITE", "1")
                    .env("PYTHONDONTWRITEBYTECODE", "1")
                    .env("PYTHONUTF8", "1")
                    .env("PYTORCH_ENABLE_MPS_FALLBACK", "1")
                    .env("OMP_NUM_THREADS", "2");
                cmd
            }
            VerifiedRuntimeKind::CoreML => {
                let helper = coreml_helper.ok_or(WorkerFault::Exited)?;
                let models = runtime.coreml_models().ok_or(WorkerFault::Exited)?;
                let mut cmd = Command::new(helper);
                cmd.arg("--model-dir")
                    .arg(runtime.root())
                    .arg("--acoustic")
                    .arg(&models.acoustic)
                    .arg("--main")
                    .arg(&models.main)
                    .arg("--speaker")
                    .arg(&models.speaker)
                    .args(extra_args)
                    .current_dir(runtime.root())
                    .env_clear()
                    .env("PATH", "/usr/bin:/bin")
                    .env("TMPDIR", std::env::temp_dir());
                cmd
            }
        };
        let mut child = command
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| WorkerFault::Exited)?;
        let stdin = child.stdin.take().ok_or(WorkerFault::Exited)?;
        let mut stdout = child.stdout.take().ok_or(WorkerFault::Exited)?;
        let mut err = child.stderr.take().ok_or(WorkerFault::Exited)?;
        let (tx, frames) = mpsc::channel(4);
        let reader = tokio::spawn(async move {
            loop {
                let frame = FrameCodec::read(&mut stdout).await;
                let failed = frame.is_err();
                if tx.send(frame).await.is_err() || failed {
                    break;
                }
            }
        });
        let stderr = tokio::spawn(async move {
            let mut ring = [0; 4096];
            let mut offset = 0;
            while let Ok(n) = err.read(&mut ring[offset..]).await {
                if n == 0 {
                    break;
                }
                offset = (offset + n) % ring.len();
            }
        });
        Ok(Self::new(SubprocessWorkerTransport {
            child,
            stdin,
            frames,
            reader,
            stderr,
        }))
    }
    pub fn pid(&self) -> u32 {
        self.transport.child.id().unwrap_or_default()
    }
}
impl<T: VoiceWorkerTransport> WorkerSupervisor<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }
    pub async fn shutdown(&mut self) {
        if !matches!(
            timeout(CANCEL_GRACE, async {
                self.transport
                    .send(&Frame::new(FrameKind::Shutdown, 0, 0))
                    .await?;
                self.transport.wait().await;
                Ok::<_, WorkerFault>(())
            })
            .await,
            Ok(Ok(()))
        ) {
            let _ = timeout(
                Duration::from_secs(1).saturating_sub(CANCEL_GRACE),
                self.transport.kill(),
            )
            .await;
        }
    }
    pub async fn terminate(&mut self) {
        let _ = timeout(Duration::from_secs(1), self.transport.kill()).await;
    }
}
