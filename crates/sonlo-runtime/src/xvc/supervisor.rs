use super::{Frame, FrameCodec, FrameKind, VerifiedRuntime, WorkerFault};
use crate::voice_stage::CANCEL_GRACE;
use std::{future::Future, process::Stdio, time::Duration};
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

impl WorkerSupervisor {
    pub fn spawn(runtime: &VerifiedRuntime, extra_args: &[String]) -> Result<Self, WorkerFault> {
        #[cfg(test)]
        super::RUNTIME_ACCESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut child = Command::new(runtime.interpreter())
            .args(["-I", "-s", "-B"])
            .arg(runtime.entrypoint())
            .args(extra_args)
            .current_dir(runtime.root())
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", std::env::temp_dir())
            .env("PYTHONNOUSERSITE", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env("PYTHONUTF8", "1")
            .env("PYTORCH_ENABLE_MPS_FALLBACK", "1")
            .env("OMP_NUM_THREADS", "2")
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
