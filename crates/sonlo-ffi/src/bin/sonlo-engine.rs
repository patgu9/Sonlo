//! Private stdin/stdout UTF-8 JSON-lines helper binary for the Sonlo macOS menubar app.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use zeroize::Zeroizing;

use sonlo_ffi::{
    FfiAppEvent, FfiDeviceSnapshot, FfiError, FfiSessionConfig, NativeAppEngine, NativeEventSink,
};

trait EngineFacade {
    fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError>;
    fn start_session(
        &self,
        config: FfiSessionConfig,
        api_key: Zeroizing<String>,
        sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError>;
    fn ptt_down(&self) -> Result<(), FfiError>;
    fn ptt_up(&self) -> Result<(), FfiError>;
    fn on_screen_lock(&self) -> Result<(), FfiError>;
    fn stop_session(&self) -> Result<(), FfiError>;
}

impl EngineFacade for NativeAppEngine {
    fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError> {
        Self::inspect_devices(self)
    }

    fn start_session(
        &self,
        config: FfiSessionConfig,
        api_key: Zeroizing<String>,
        sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError> {
        Self::start_session(self, config, api_key, sink)
    }

    fn ptt_down(&self) -> Result<(), FfiError> {
        Self::ptt_down(self)
    }

    fn ptt_up(&self) -> Result<(), FfiError> {
        Self::ptt_up(self)
    }

    fn on_screen_lock(&self) -> Result<(), FfiError> {
        Self::on_screen_lock(self)
    }

    fn stop_session(&self) -> Result<(), FfiError> {
        Self::stop_session(self)
    }
}

fn resolve_manifest_path_near_exe(_exe_path: &Path) -> Option<PathBuf> {
    None
}

fn sanitize_event(event: FfiAppEvent) -> FfiAppEvent {
    event
}

fn run_session_loop<E, R, W>(engine: &E, reader: R, writer: W)
where
    E: EngineFacade,
    R: BufRead,
    W: Write + Send + 'static,
{
    let _ = (
        engine,
        reader,
        writer,
        E::inspect_devices,
        E::start_session,
        E::ptt_down,
        E::ptt_up,
        E::on_screen_lock,
        E::stop_session,
    );
}

fn main() -> ExitCode {
    let _ = (resolve_manifest_path_near_exe, sanitize_event);
    let Ok(engine) = NativeAppEngine::new() else {
        return ExitCode::FAILURE;
    };
    run_session_loop(&engine, io::stdin().lock(), io::stdout());
    ExitCode::SUCCESS
}
