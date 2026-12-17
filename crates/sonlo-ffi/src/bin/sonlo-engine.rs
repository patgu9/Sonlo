//! Private stdin/stdout UTF-8 JSON-lines helper binary for the Sonlo macOS menubar app.

#![forbid(unsafe_code)]

use std::fmt;
use std::io::{self, BufRead, Write};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use sonlo_core::languages::normalize_language_code;
use zeroize::{Zeroize, Zeroizing};

use sonlo_ffi::{
    voice_operations::{
        check_personal_voice_runtime, delete_personal_voice, extract_personal_voice,
        list_personal_voices, profile_root, render_personal_voice_preview,
    },
    FfiAppEvent, FfiDeviceSnapshot, FfiError, FfiPersonalVoiceConfig, FfiPersonalVoiceTaskResult,
    FfiSessionConfig, FfiVoiceProfileSummary, FfiVoiceRuntimeStatus, NativeAppEngine,
    NativeEventSink, StartSecrets,
};
use sonlo_runtime::{
    profile::{CommitGate, ProfileKey, TempRecordingGuard},
    xvc::Cancellation,
};

#[path = "sonlo-engine/catalog.rs"]
mod catalog;

fn optional_secret<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Zeroizing<String>>, D::Error> {
    Option::<String>::deserialize(d).map(|v| v.map(Zeroizing::new))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartPersonalVoiceCommand {
    profile_id: String,
    profile_version: u16,
    step_ms: u16,
    #[serde(deserialize_with = "deserialize_zeroizing_string")]
    profile_key: Zeroizing<String>,
    #[serde(default)]
    runtime_dir: Option<String>,
    #[serde(default)]
    profile_dir: Option<String>,
}
impl fmt::Debug for StartPersonalVoiceCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartPersonalVoiceCommand")
            .field("profile_key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestLine {
    id: NonZeroU64,
    req: HelperCommand,
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
enum HelperCommand {
    Hello {
        version: u64,
    },
    SetTargetLanguage {
        request_id: u64,
        target_lang: String,
    },
    Devices {},
    PersonalVoiceCatalog {
        profile_dir: Option<String>,
        #[serde(default, deserialize_with = "optional_secret")]
        profile_key: Option<Zeroizing<String>>,
        cursor: Option<catalog::Cursor>,
    },
    PersonalVoiceRename {
        profile_id: String,
        expected_revision: String,
        #[serde(deserialize_with = "deserialize_zeroizing_string")]
        display_name: Zeroizing<String>,
        #[serde(deserialize_with = "deserialize_zeroizing_string")]
        profile_key: Zeroizing<String>,
        profile_dir: Option<String>,
    },
    PersonalVoiceDeleteNamed {
        profile_id: String,
        expected_revision: String,
        #[serde(deserialize_with = "deserialize_zeroizing_string")]
        profile_key: Zeroizing<String>,
        profile_dir: Option<String>,
    },
    PersonalVoiceList {
        #[serde(default)]
        profile_dir: Option<String>,
    },
    PersonalVoiceCheck {
        #[serde(default)]
        runtime_dir: Option<String>,
    },
    PersonalVoiceDelete {
        profile_id: String,
        #[serde(default)]
        profile_dir: Option<String>,
    },
    PersonalVoiceCancel {
        task_id: String,
    },
    PersonalVoiceExtract {
        task_id: String,
        consent_confirmed: bool,
        #[serde(deserialize_with = "deserialize_zeroizing_string")]
        profile_key: Zeroizing<String>,
        #[serde(default)]
        runtime_dir: Option<String>,
        #[serde(default)]
        profile_dir: Option<String>,
    },
    PersonalVoicePreview {
        task_id: String,
        profile_id: String,
        profile_version: u16,
        step_ms: u16,
        sample_id: String,
        #[serde(deserialize_with = "deserialize_zeroizing_string")]
        profile_key: Zeroizing<String>,
        #[serde(default)]
        runtime_dir: Option<String>,
        #[serde(default)]
        profile_dir: Option<String>,
        #[serde(default)]
        sample_dir: Option<String>,
    },
    Start {
        #[serde(default)]
        personal_voice: Option<StartPersonalVoiceCommand>,
        #[serde(deserialize_with = "deserialize_zeroizing_string")]
        api_key: Zeroizing<String>,
        target_lang: String,
        #[serde(default)]
        voice_name: Option<String>,
        #[serde(default)]
        pipeline: Option<String>,
        backup_pipeline: Option<String>,
        #[serde(default)]
        input_device_uid: Option<String>,
        input_device: Option<String>,
        #[serde(default)]
        monitor_speakers: bool,
        #[serde(default)]
        allow_offline_passthrough: bool,
    },
    Down {
        t0_uptime_raw_ns: Option<u64>,
    },
    Up {},
    Lock {},
    Stop {},
}

impl fmt::Debug for HelperCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PersonalVoiceCatalog { .. }
            | Self::PersonalVoiceRename { .. }
            | Self::PersonalVoiceDeleteNamed { .. } => {
                f.write_str("PersonalVoiceCatalog(<redacted>)")
            }
            Self::PersonalVoiceList { .. } => f.write_str("PersonalVoiceList"),
            Self::PersonalVoiceCheck { .. } => f.write_str("PersonalVoiceCheck"),
            Self::PersonalVoiceDelete { .. } => f.write_str("PersonalVoiceDelete"),
            Self::PersonalVoiceCancel { .. } => f.write_str("PersonalVoiceCancel"),
            Self::PersonalVoiceExtract { .. } => f.write_str("PersonalVoiceExtract(<redacted>)"),
            Self::PersonalVoicePreview { .. } => f.write_str("PersonalVoicePreview(<redacted>)"),
            Self::Hello { .. } => f.write_str("Hello"),
            Self::Devices {} => f.write_str("Devices"),
            Self::Start { .. } => f.write_str("Start(api_key: <redacted>)"),
            Self::SetTargetLanguage { .. } => f.write_str("SetTargetLanguage"),
            Self::Down { .. } => f.write_str("Down"),
            Self::Up {} => f.write_str("Up"),
            Self::Lock {} => f.write_str("Lock"),
            Self::Stop {} => f.write_str("Stop"),
        }
    }
}

fn deserialize_zeroizing_string<'de, D>(deserializer: D) -> Result<Zeroizing<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(Zeroizing::new)
}

#[derive(Serialize)]
struct ResponseLine {
    id: NonZeroU64,
    reply: Reply,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Hello {
        version: u64,
        capabilities: &'static [&'static str],
    },
    Devices(FfiDeviceSnapshot),
    PersonalVoiceCatalog(catalog::Page),
    PersonalVoices(Vec<FfiVoiceProfileSummary>),
    PersonalVoiceRuntime(FfiVoiceRuntimeStatus),
    Accepted {
        task_id: String,
    },
    Started {},
    Ok {},
    Failure(&'static str),
}

#[derive(Serialize)]
struct FailureResponse<'a> {
    failure: &'a str,
}

struct JsonLineWriter<W: Write> {
    out: Mutex<W>,
}

impl<W: Write> JsonLineWriter<W> {
    fn new(writer: W) -> Self {
        Self {
            out: Mutex::new(writer),
        }
    }

    fn write_json<T: Serialize>(&self, payload: &T) {
        let Ok(encoded) = serde_json::to_string(payload).map(Zeroizing::new) else {
            return;
        };
        if let Ok(mut guard) = self.out.lock() {
            let _ = guard.write_all(encoded.as_bytes());
            let _ = guard.write_all(b"\n");
            let _ = guard.flush();
        }
    }

    fn write_failure(&self, code: &str) {
        self.write_json(&FailureResponse { failure: code });
    }
}

#[derive(Clone, Copy)]
struct LanguageRequest {
    id: u64,
    target: &'static str,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum SwitchStatus {
    Ready,
    Busy,
    Rejected,
}

struct StdoutEventSink<W: Write> {
    writer: Arc<JsonLineWriter<W>>,
    pending: Mutex<Option<LanguageRequest>>,
    starting: Mutex<Option<NonZeroU64>>,
    through_turn: AtomicU64,
}

impl<W: Write> StdoutEventSink<W> {
    fn acknowledge_start(&self) {
        let mut pending = self.starting.lock().expect("start reply");
        if let Some(id) = pending.take() {
            self.writer.write_json(&ResponseLine {
                id,
                reply: Reply::Started {},
            });
        }
    }
    fn respond(&self, request: LanguageRequest, status: SwitchStatus) {
        self.writer
            .write_json(&serde_json::json!({"LanguageSwitchResult": {
                "request_id": request.id,
                "target_lang": request.target,
                "status": status,
                "through_turn_gen": self.through_turn.load(Ordering::Relaxed),
            }}));
    }

    fn finish(&self, status: SwitchStatus, matches: impl FnOnce(&LanguageRequest) -> bool) {
        let request = self
            .pending
            .lock()
            .expect("language request")
            .take_if(|r| matches(r));
        if let Some(request) = request {
            self.respond(request, status);
        }
    }

    fn switch(&self, engine: &impl EngineFacade, id: u64, lang: &str) -> Reply {
        let Some(target) = normalize_language_code(lang) else {
            return Reply::Failure("invalid_config");
        };
        let request = LanguageRequest { id, target };
        {
            let mut pending = self.pending.lock().expect("language request");
            if pending.is_some() {
                drop(pending);
                self.respond(request, SwitchStatus::Busy);
                return Reply::Ok {};
            }
            *pending = Some(request);
        }
        if engine.set_target_language(target).is_err() {
            self.finish(SwitchStatus::Rejected, |r| r.id == id);
        }
        Reply::Ok {}
    }
}

impl<W: Write + Send + 'static> NativeEventSink for StdoutEventSink<W> {
    fn on_turn_started(&self, turn_gen: u64) {
        self.through_turn.fetch_max(turn_gen, Ordering::Relaxed);
    }

    fn on_language_rejected(&self, busy: bool, _: String) {
        self.finish(
            if busy {
                SwitchStatus::Busy
            } else {
                SwitchStatus::Rejected
            },
            |_| true,
        );
    }

    fn on_diagnostic(&self, diagnostic: sonlo_ffi::FfiDiagnostic) {
        self.writer.write_json(&diagnostic);
    }

    fn on_event(&self, event: FfiAppEvent) {
        if matches!(event, FfiAppEvent::PreparingVoice { .. }) {
            self.acknowledge_start();
        }
        match &event {
            FfiAppEvent::SessionReady {
                target_lang,
                route,
                aec_status,
                confirmed,
            } => {
                self.writer.write_json(&serde_json::json!({"SessionReady": {
                    "target_lang": target_lang, "route": route, "aec_status": aec_status,
                    "live_language": true, "confirmed": confirmed,
                }}));
                return;
            }
            FfiAppEvent::LanguageChanged {
                target_lang,
                ready: true,
            } => {
                self.finish(SwitchStatus::Ready, |r| r.target == target_lang.as_str());
            }
            _ => {}
        }
        let sanitized = sanitize_event(event);
        self.writer.write_json(&sanitized);
    }
}

trait EngineFacade {
    fn set_target_language(&self, lang: &str) -> Result<(), FfiError>;
    fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError>;
    fn start_session(
        &self,
        config: FfiSessionConfig,
        secrets: StartSecrets,
        sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError>;
    fn ptt_down(&self, raw: Option<u64>) -> Result<(), FfiError>;
    fn ptt_up(&self) -> Result<(), FfiError>;
    fn on_screen_lock(&self) -> Result<(), FfiError>;
    fn stop_session(&self) -> Result<(), FfiError>;
}

impl EngineFacade for NativeAppEngine {
    fn set_target_language(&self, lang: &str) -> Result<(), FfiError> {
        Self::set_target_language(self, lang)
    }

    fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError> {
        Self::inspect_devices(self)
    }

    fn start_session(
        &self,
        config: FfiSessionConfig,
        secrets: StartSecrets,
        sink: Arc<dyn NativeEventSink>,
    ) -> Result<(), FfiError> {
        Self::start_session_with_secrets(self, config, secrets, sink)
    }

    fn ptt_down(&self, raw: Option<u64>) -> Result<(), FfiError> {
        match raw {
            Some(ns) => self.ptt_down_at(ns),
            None => Self::ptt_down(self),
        }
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

fn ffi_error_code(err: &FfiError) -> &'static str {
    match err {
        FfiError::AlreadyRunning => "already_running",
        FfiError::NotRunning => "not_running",
        FfiError::InvalidConfig(_) => "invalid_config",
        FfiError::Runtime(_) => "runtime_error",
        FfiError::Audio(_) => "audio_error",
    }
}

fn resolve_manifest_path_near_exe(exe_path: &Path) -> Option<PathBuf> {
    const REL_MANIFEST: &str = "drivers/macos-blackhole/generated/device-manifest.json";
    let exe_dir = exe_path.parent()?;
    for candidate in [
        exe_dir.join("device-manifest.json"),
        exe_dir.join(REL_MANIFEST),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(contents_dir) = exe_dir.parent() {
        for candidate in [
            contents_dir.join("Resources/device-manifest.json"),
            contents_dir.join("Resources").join(REL_MANIFEST),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    for ancestor in exe_dir.ancestors().skip(1) {
        let candidate = ancestor.join(REL_MANIFEST);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn ensure_manifest_env() {
    let has_env = std::env::var_os("SONLO_DEVICE_MANIFEST_PATH").is_some_and(|v| !v.is_empty());
    if has_env {
        return;
    }
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(manifest_path) = resolve_manifest_path_near_exe(&exe_path) {
            std::env::set_var("SONLO_DEVICE_MANIFEST_PATH", manifest_path);
        }
    }
}

fn sanitize_event(event: FfiAppEvent) -> FfiAppEvent {
    match event {
        FfiAppEvent::Error { .. } => FfiAppEvent::Error {
            message: "session_error".to_string(),
        },
        FfiAppEvent::ConnectionStatus { degraded, .. } => FfiAppEvent::ConnectionStatus {
            degraded,
            message: if degraded {
                "connection_degraded".to_string()
            } else {
                "reconnected".to_string()
            },
        },
        FfiAppEvent::VoicePreparationFailed { code, .. } => {
            let code = match code.as_str() {
                "timeout"
                | "profile_failed"
                | "worker_failed"
                | "runtime_unavailable"
                | "invalid_manifest"
                | "incompatible_runtime"
                | "invalid_runtime_path"
                | "invalid_interpreter"
                | "size_mismatch"
                | "checksum_mismatch"
                | "recording_rejected" => code,
                _ => "preparation_failed".into(),
            };
            FfiAppEvent::VoicePreparationFailed {
                message: code.clone(),
                code,
            }
        }
        FfiAppEvent::VoiceWorkerFailed { code, .. } => {
            let code = match code.as_str() {
                "protocol" | "exited" | "unresponsive" | "sample_count_mismatch" => code,
                _ => "worker_failed".into(),
            };
            FfiAppEvent::VoiceWorkerFailed {
                message: code.clone(),
                code,
            }
        }
        FfiAppEvent::VoiceTurnFaulted {
            turn_gen,
            reason,
            active_tier,
            recommended_tier,
        } => {
            let reason = match reason.as_str() {
                "buffer_cap_exceeded"
                | "step_timeout"
                | "sustained_overload"
                | "closed"
                | "playback_full" => reason,
                _ => "turn_failed".into(),
            };
            FfiAppEvent::VoiceTurnFaulted {
                turn_gen,
                reason,
                active_tier,
                recommended_tier,
            }
        }
        other => other,
    }
}

const MAX_COMMAND_LINE_BYTES: usize = 64 * 1024;

enum LineStatus {
    Ready,
    Oversized,
    Eof,
}

fn read_bounded_line(
    reader: &mut impl BufRead,
    raw_line: &mut Zeroizing<Vec<u8>>,
) -> io::Result<LineStatus> {
    raw_line.zeroize();
    let mut status = LineStatus::Ready;
    loop {
        let buf = match reader.fill_buf() {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if buf.is_empty() {
            return Ok(if raw_line.is_empty() {
                LineStatus::Eof
            } else {
                status
            });
        }
        let newline = buf.iter().position(|&byte| byte == b'\n');
        let len = newline.unwrap_or(buf.len());
        let remaining = MAX_COMMAND_LINE_BYTES - raw_line.len();
        raw_line.extend_from_slice(&buf[..len.min(remaining)]);
        if len > remaining {
            status = LineStatus::Oversized;
        }
        reader.consume(len + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(status);
        }
    }
}

struct ActiveTask {
    id: String,
    cancel: Cancellation,
    gate: Arc<CommitGate>,
    thread: std::thread::JoinHandle<()>,
    done: Arc<std::sync::atomic::AtomicBool>,
}
impl ActiveTask {
    fn stop(self) {
        self.gate.cancel();
        self.cancel.cancel();
        let _ = self.thread.join();
    }
}
async fn run_task(
    command: HelperCommand,
    recording: Option<TempRecordingGuard>,
    cancel: &Cancellation,
    gate: &CommitGate,
    result: &mut FfiPersonalVoiceTaskResult,
) -> Result<(), &'static str> {
    match command {
        HelperCommand::PersonalVoiceExtract {
            task_id: _,
            consent_confirmed,
            profile_key,
            runtime_dir,
            profile_dir,
        } => {
            let root = profile_root(profile_dir.as_deref().map(Path::new))
                .map_err(|_| "profile_failed")?;
            result.profile = Some(
                extract_personal_voice(
                    recording.ok_or("invalid_recording")?,
                    consent_confirmed,
                    &profile_key,
                    runtime_dir.as_deref().map(Path::new),
                    &root,
                    cancel,
                    gate,
                )
                .await?,
            );
        }
        HelperCommand::PersonalVoicePreview {
            task_id,
            profile_key,
            profile_id,
            profile_version,
            step_ms,
            sample_id,
            sample_dir,
            profile_dir,
            runtime_dir,
        } => {
            let config = FfiPersonalVoiceConfig {
                profile_id,
                profile_version,
                step_ms,
                profile_dir,
                runtime_dir,
            };
            let (artifact, duration) = render_personal_voice_preview(
                &task_id,
                &config,
                &profile_key,
                &sample_id,
                sample_dir.as_deref().map(Path::new),
                cancel,
            )
            .await?;
            result.preview_artifact_id = Some(artifact);
            result.duration_ms = Some(duration);
        }
        _ => return Err("invalid_config"),
    }
    Ok(())
}
fn launch_task<W: Write + Send + 'static>(
    command: HelperCommand,
    task_id: String,
    recording: Option<TempRecordingGuard>,
    id: NonZeroU64,
    sink: Arc<StdoutEventSink<W>>,
) -> io::Result<ActiveTask> {
    let cancel = Cancellation::default();
    let token = cancel.clone();
    let gate = Arc::new(CommitGate::default());
    let commit = gate.clone();
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let finished = done.clone();
    let task = task_id.clone();
    let thread = std::thread::Builder::new()
        .name("sonlo-voice-task".into())
        .spawn(move || {
            sink.writer.write_json(&ResponseLine {
                id,
                reply: Reply::Accepted {
                    task_id: task.clone(),
                },
            });
            let mut result = FfiPersonalVoiceTaskResult {
                task_id: task,
                ok: false,
                error_code: None,
                profile: None,
                preview_artifact_id: None,
                duration_ms: None,
            };
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => {
                    let outcome =
                        rt.block_on(run_task(command, recording, &token, &commit, &mut result));
                    rt.shutdown_background();
                    outcome
                }
                Err(_) => Err("runtime_error"),
            };
            result.ok = outcome.is_ok();
            result.error_code = outcome.err().map(String::from);
            finished.store(true, Ordering::Release);
            sink.on_event(FfiAppEvent::PersonalVoiceTaskResult(result));
        })?;
    Ok(ActiveTask {
        id: task_id,
        cancel,
        gate,
        thread,
        done,
    })
}

fn run_session_loop<E, R, W>(engine: &E, mut reader: R, writer: W)
where
    E: EngineFacade,
    R: BufRead,
    W: Write + Send + 'static,
{
    let line_writer = Arc::new(JsonLineWriter::new(writer));
    let sink = Arc::new(StdoutEventSink {
        writer: Arc::clone(&line_writer),
        pending: Mutex::new(None),
        starting: Mutex::new(None),
        through_turn: AtomicU64::new(0),
    });
    let mut raw_line = Zeroizing::new(Vec::with_capacity(MAX_COMMAND_LINE_BYTES));
    let mut session_started = false;
    let mut last_id = 0;
    let mut compatible = false;
    let mut active: Option<ActiveTask> = None;

    loop {
        match read_bounded_line(&mut reader, &mut raw_line) {
            Ok(LineStatus::Eof) | Err(_) => {
                if session_started {
                    let _ = engine.stop_session();
                }
                break;
            }
            Ok(LineStatus::Oversized) => {
                line_writer.write_failure("invalid_command");
                continue;
            }
            Ok(LineStatus::Ready) => {}
        }

        let Ok(text) = std::str::from_utf8(&raw_line) else {
            line_writer.write_failure("invalid_command");
            continue;
        };
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(RequestLine { id, req }) = serde_json::from_str(trimmed) else {
            line_writer.write_failure("invalid_command");
            continue;
        };
        raw_line.zeroize();
        let respond = |reply| line_writer.write_json(&ResponseLine { id, reply });
        if id.get() <= last_id {
            respond(Reply::Failure("invalid_command"));
            continue;
        }
        last_id = id.get();
        if !compatible && !matches!(req, HelperCommand::Hello { .. }) {
            respond(Reply::Failure("engine_incompatible"));
            continue;
        }

        match req {
            HelperCommand::Hello { version } => {
                if version == 1 && last_id == 1 {
                    compatible = true;
                    respond(Reply::Hello {
                        version: 1,
                        capabilities: &[
                            "devices",
                            "session",
                            "pipeline:live-prompt",
                            "pipeline:live-translate",
                            "voice_name",
                            "personal_voice",
                            "personal_voice_names_v1",
                        ],
                    });
                } else {
                    respond(Reply::Failure("engine_incompatible"));
                }
            }
            HelperCommand::SetTargetLanguage {
                request_id,
                target_lang,
            } => respond(sink.switch(engine, request_id, &target_lang)),
            HelperCommand::Devices {} => match engine.inspect_devices() {
                Ok(devices) => respond(Reply::Devices(devices)),
                Err(err) => respond(Reply::Failure(ffi_error_code(&err))),
            },
            HelperCommand::PersonalVoiceCatalog { .. }
            | HelperCommand::PersonalVoiceRename { .. }
            | HelperCommand::PersonalVoiceDeleteNamed { .. } => {
                if session_started {
                    respond(Reply::Failure("session_active"));
                } else {
                    respond(catalog::handle(id, req).unwrap_or_else(Reply::Failure));
                }
            }
            HelperCommand::PersonalVoiceList { profile_dir } => {
                respond(
                    match list_personal_voices(profile_dir.as_deref().map(Path::new)) {
                        Ok(rows) => Reply::PersonalVoices(rows),
                        Err(e) => Reply::Failure(ffi_error_code(&e)),
                    },
                );
            }
            HelperCommand::PersonalVoiceCheck { runtime_dir } => {
                respond(Reply::PersonalVoiceRuntime(check_personal_voice_runtime(
                    runtime_dir.as_deref().map(Path::new),
                )));
            }
            HelperCommand::PersonalVoiceDelete {
                profile_id,
                profile_dir,
            } => respond(
                match delete_personal_voice(&profile_id, profile_dir.as_deref().map(Path::new)) {
                    Err(FfiError::AlreadyRunning) => Reply::Failure("session_active"),
                    Err(FfiError::Runtime(code)) if code == "profile_key_required" => {
                        Reply::Failure("profile_key_required")
                    }
                    Err(FfiError::Runtime(code)) if code == "cleanup_pending" => {
                        Reply::Failure("cleanup_pending")
                    }
                    other => control_reply(other),
                },
            ),
            HelperCommand::PersonalVoiceCancel { task_id } => {
                if let Some(task) = active.as_ref().filter(|t| t.id == task_id) {
                    task.gate.cancel();
                    task.cancel.cancel();
                }
                respond(Reply::Ok {});
            }
            HelperCommand::PersonalVoiceExtract { ref task_id, .. }
            | HelperCommand::PersonalVoicePreview { ref task_id, .. } => {
                if !(1..=64).contains(&task_id.len())
                    || !task_id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                {
                    respond(Reply::Failure("invalid_config"));
                    continue;
                }
                let recording = if let HelperCommand::PersonalVoiceExtract { profile_dir, .. } =
                    &req
                {
                    let Ok(root) = profile_root(profile_dir.as_deref().map(Path::new)) else {
                        respond(Reply::Failure("runtime_error"));
                        continue;
                    };
                    let Ok(guard) = TempRecordingGuard::new(&root.join("tasks"), task_id) else {
                        respond(Reply::Failure("invalid_config"));
                        continue;
                    };
                    Some(guard)
                } else {
                    None
                };
                if active
                    .as_ref()
                    .is_some_and(|t| !t.done.load(Ordering::Acquire))
                {
                    drop(recording);
                    respond(Reply::Failure("session_active"));
                    continue;
                }
                if let Some(task) = active.take() {
                    task.stop();
                }
                let task_id = task_id.clone();
                match launch_task(req, task_id, recording, id, sink.clone()) {
                    Ok(task) => active = Some(task),
                    Err(_) => respond(Reply::Failure("runtime_error")),
                }
            }
            HelperCommand::Start {
                personal_voice,
                api_key,
                allow_offline_passthrough,
                voice_name,
                pipeline,
                backup_pipeline,
                target_lang,
                input_device_uid,
                input_device,
                monitor_speakers,
            } => {
                if session_started {
                    respond(Reply::Failure("already_running"));
                    continue;
                }
                let (personal_voice, profile_key) = if let Some(pv) = personal_voice {
                    let Ok(key) = ProfileKey::from_base64(&pv.profile_key) else {
                        respond(Reply::Failure("invalid_config"));
                        continue;
                    };
                    (
                        Some(FfiPersonalVoiceConfig {
                            profile_id: pv.profile_id,
                            profile_version: pv.profile_version,
                            step_ms: pv.step_ms,
                            runtime_dir: pv.runtime_dir,
                            profile_dir: pv.profile_dir,
                        }),
                        Some(key),
                    )
                } else {
                    (None, None)
                };
                let mut config = FfiSessionConfig {
                    personal_voice,
                    allow_offline_passthrough,
                    voice_name,
                    pipeline,
                    backup_pipeline,
                    system_prompt: None,
                    terms_prompt: None,
                    provider: "gemini".to_string(),
                    model: None,
                    endpoint_url: None,
                    target_lang,
                    source_lang: None,
                    input_device_uid,
                    input_device,
                    aec_mode: "auto".to_string(),
                    monitor_speakers,
                    mock_local: false,
                };
                if let Err(error) = config.mic_selector() {
                    respond(Reply::Failure(ffi_error_code(&error)));
                    continue;
                }
                config.input_device = config.input_device.filter(|name| !name.trim().is_empty());
                let personal = config.personal_voice.is_some();
                if personal {
                    *sink.starting.lock().expect("start reply") = Some(id);
                }
                match engine.start_session(
                    config,
                    StartSecrets {
                        api_key,
                        profile_key,
                    },
                    sink.clone(),
                ) {
                    Ok(()) => {
                        session_started = true;
                        if personal {
                            sink.acknowledge_start();
                        } else {
                            respond(Reply::Started {});
                        }
                    }
                    Err(err) => {
                        sink.starting.lock().expect("start reply").take();
                        respond(Reply::Failure(ffi_error_code(&err)));
                    }
                }
            }
            HelperCommand::Down { t0_uptime_raw_ns } => {
                respond(control_reply(engine.ptt_down(t0_uptime_raw_ns)));
            }
            HelperCommand::Up {} => respond(control_reply(engine.ptt_up())),
            HelperCommand::Lock {} | HelperCommand::Stop {} => {
                let release = if matches!(req, HelperCommand::Lock {}) {
                    idle_is_success(engine.on_screen_lock())
                } else {
                    Ok(())
                };
                let stop = idle_is_success(engine.stop_session());
                respond(control_reply(release.and(stop)));
                break;
            }
        }
    }
    if let Some(task) = active {
        task.stop();
    }
}

fn idle_is_success(result: Result<(), FfiError>) -> Result<(), FfiError> {
    match result {
        Err(FfiError::NotRunning) => Ok(()),
        other => other,
    }
}

fn control_reply(result: Result<(), FfiError>) -> Reply {
    match result {
        Ok(()) => Reply::Ok {},
        Err(err) => Reply::Failure(ffi_error_code(&err)),
    }
}

fn main() -> ExitCode {
    ensure_manifest_env();
    let Ok(engine) = NativeAppEngine::new() else {
        JsonLineWriter::new(io::stdout()).write_failure("engine_init_failed");
        return ExitCode::FAILURE;
    };
    run_session_loop(&engine, io::stdin().lock(), io::stdout());
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::io::Cursor;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use serde_json::{json, Value};
    use sonlo_audio::devices::OutputRouteKind;
    use sonlo_audio::platform::PlatformAecCapability;
    use sonlo_core::TransportState;
    use sonlo_ffi::{FfiAudioDevice, FfiPlatform};

    #[derive(Clone)]
    struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

    impl SharedBuffer {
        fn new() -> Self {
            Self(Arc::new(Mutex::new(Vec::new())))
        }

        fn contents(&self) -> String {
            let bytes = self.0.lock().expect("buffer lock").clone();
            String::from_utf8(bytes).expect("stdout must be valid UTF-8")
        }

        fn json_lines(&self) -> Vec<Value> {
            self.contents()
                .lines()
                .map(|line| {
                    serde_json::from_str(line).expect("each stdout line must be valid JSON")
                })
                .collect()
        }
    }

    impl Write for SharedBuffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("buffer lock").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum EngineCall {
        Devices,
        Start,
        Down,
        Up,
        Lock,
        Stop,
    }

    struct FakeEngine {
        calls: Mutex<Vec<EngineCall>>,
        started_configs: Mutex<Vec<FfiSessionConfig>>,
        started_keys: Mutex<Vec<String>>,
        devices_result: Mutex<Result<FfiDeviceSnapshot, FfiError>>,
        start_events: Mutex<Vec<FfiAppEvent>>,
        down_error: Mutex<Option<FfiError>>,
        up_error: Mutex<Option<FfiError>>,
        emit_stopped_on_stop: bool,
        natural_exit_on_start: bool,
        running: Mutex<bool>,
        sink: Mutex<Option<Arc<dyn NativeEventSink>>>,
    }

    impl FakeEngine {
        fn new() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                started_configs: Mutex::new(Vec::new()),
                started_keys: Mutex::new(Vec::new()),
                devices_result: Mutex::new(Ok(FfiDeviceSnapshot {
                    platform: FfiPlatform::MacOs,
                    physical_mics: vec![FfiAudioDevice {
                        uid_reliable: false,
                        uid: "mic-1".into(),
                        name: "Built-in Mic".into(),
                        is_default: true,
                    }],
                    virtual_mic_ready: true,
                    default_mic_loopback: false,
                    output_route: OutputRouteKind::Headphones,
                    aec_capability: PlatformAecCapability::MacOsVoiceProcessingIo,
                })),
                start_events: Mutex::new(Vec::new()),
                down_error: Mutex::new(None),
                up_error: Mutex::new(None),
                emit_stopped_on_stop: true,
                natural_exit_on_start: false,
                running: Mutex::new(false),
                sink: Mutex::new(None),
            }
        }

        fn with_start_events(self, events: Vec<FfiAppEvent>) -> Self {
            *self.start_events.lock().expect("start_events lock") = events;
            self
        }

        fn calls(&self) -> Vec<EngineCall> {
            self.calls.lock().expect("calls lock").clone()
        }

        fn started_configs(&self) -> Vec<FfiSessionConfig> {
            self.started_configs
                .lock()
                .expect("started_configs lock")
                .clone()
        }

        fn started_keys(&self) -> Vec<String> {
            self.started_keys.lock().expect("started_keys lock").clone()
        }
    }

    impl EngineFacade for FakeEngine {
        fn set_target_language(&self, lang: &str) -> Result<(), FfiError> {
            let guard = self.sink.lock().expect("sink");
            let sink = guard.as_ref().ok_or(FfiError::NotRunning)?;
            match lang {
                "ja" => {
                    sink.on_turn_started(7);
                    sink.on_event(FfiAppEvent::LanguageChanged {
                        target_lang: lang.into(),
                        ready: false,
                    });
                    sink.on_event(FfiAppEvent::LanguageChanged {
                        target_lang: "fr".into(),
                        ready: true,
                    });
                    sink.on_event(FfiAppEvent::Error {
                        message: "private".into(),
                    });
                    sink.on_event(FfiAppEvent::LanguageChanged {
                        target_lang: lang.into(),
                        ready: true,
                    });
                }
                "fr" => sink.on_language_rejected(true, "private".into()),
                "de" => sink.on_language_rejected(false, "private".into()),
                "es" => return Err(FfiError::Runtime("private".into())),
                "it" => {}
                _ => panic!("unexpected language"),
            }
            Ok(())
        }

        fn inspect_devices(&self) -> Result<FfiDeviceSnapshot, FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Devices);
            self.devices_result.lock().expect("devices lock").clone()
        }

        fn start_session(
            &self,
            config: FfiSessionConfig,
            secrets: StartSecrets,
            sink: Arc<dyn NativeEventSink>,
        ) -> Result<(), FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Start);
            let mut running = self.running.lock().expect("running lock");
            if *running {
                return Err(FfiError::AlreadyRunning);
            }
            self.started_configs
                .lock()
                .expect("started_configs lock")
                .push(config);
            self.started_keys
                .lock()
                .expect("started_keys lock")
                .push(secrets.api_key.as_str().to_string());
            let events = self.start_events.lock().expect("start_events lock").clone();
            for event in events {
                sink.on_event(event);
            }
            if self.natural_exit_on_start {
                sink.on_event(FfiAppEvent::SessionStopped { turns_completed: 0 });
                *running = false;
            } else {
                *self.sink.lock().expect("sink lock") = Some(sink);
                *running = true;
            }
            Ok(())
        }

        fn ptt_down(&self, _raw: Option<u64>) -> Result<(), FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Down);
            if let Some(err) = self.down_error.lock().expect("down_error lock").clone() {
                return Err(err);
            }
            if !*self.running.lock().expect("running lock") {
                return Err(FfiError::NotRunning);
            }
            Ok(())
        }

        fn ptt_up(&self) -> Result<(), FfiError> {
            self.calls.lock().expect("calls lock").push(EngineCall::Up);
            if let Some(err) = self.up_error.lock().expect("up_error lock").clone() {
                return Err(err);
            }
            if !*self.running.lock().expect("running lock") {
                return Err(FfiError::NotRunning);
            }
            Ok(())
        }

        fn on_screen_lock(&self) -> Result<(), FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Lock);
            if !*self.running.lock().expect("running lock") {
                return Err(FfiError::NotRunning);
            }
            if let Some(sink) = self.sink.lock().expect("sink lock").as_ref() {
                sink.on_event(FfiAppEvent::ScreenLockReleased {
                    state: TransportState::Ready,
                });
            }
            Ok(())
        }

        fn stop_session(&self) -> Result<(), FfiError> {
            self.calls
                .lock()
                .expect("calls lock")
                .push(EngineCall::Stop);
            let mut running = self.running.lock().expect("running lock");
            if !*running {
                return Err(FfiError::NotRunning);
            }
            *running = false;
            if let Some(sink) = self.sink.lock().expect("sink lock").take() {
                if self.emit_stopped_on_stop {
                    sink.on_event(FfiAppEvent::SessionStopped { turns_completed: 1 });
                }
            }
            Ok(())
        }
    }

    /// [TC-FFI-021] Only matching readiness resolves a pending switch.
    #[test]
    fn helper_language_switch_correlates_results_and_redacts_errors() {
        let engine = FakeEngine::new().with_start_events(vec![FfiAppEvent::SessionReady {
            target_lang: "en".into(),
            route: "mic".into(),
            aec_status: "active".into(),
            confirmed: None,
        }]);
        let mut input =
            String::from("{\"cmd\":\"start\",\"api_key\":\"mock\",\"target_lang\":\"en\"}\n");
        for (id, lang) in ["ja", "fr", "de", "es", "it", "ja", "private"]
            .iter()
            .enumerate()
        {
            input.push_str(
                &json!({"cmd":"set_target_language","request_id":id,"target_lang":lang})
                    .to_string(),
            );
            input.push('\n');
        }
        let output = SharedBuffer::new();
        run_session_loop(&engine, requests(input), output.clone());
        let lines = output.json_lines();
        assert_eq!(lines[0], example("compatible"));
        assert_eq!(lines[1]["SessionReady"]["live_language"], true);
        for id in 3..=8 {
            assert!(lines.contains(&json!({"id":id,"reply":{"ok":{}}})));
        }
        assert!(!output.contents().contains("private"));
        let results: Vec<_> = lines
            .iter()
            .filter_map(|v| v.get("LanguageSwitchResult").cloned())
            .collect();
        let result = |id: u64, lang: &str, status: &str| json!({"request_id":id,"target_lang":lang,"status":status,"through_turn_gen":7});
        assert_eq!(
            results,
            vec![
                result(0, "ja", "ready"),
                result(1, "fr", "busy"),
                result(2, "de", "rejected"),
                result(3, "es", "rejected"),
                result(5, "ja", "busy"),
            ]
        );
        let error = lines
            .iter()
            .position(|v| v["Error"]["message"] == "session_error")
            .expect("unrelated error");
        assert!(
            error
                < lines
                    .iter()
                    .position(|v| v.get("LanguageSwitchResult").is_some())
                    .expect("ready")
        );
        assert!(lines.contains(&json!({"id":9,"reply":{"failure":"invalid_config"}})));
    }

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "sonlo_engine_test_{label}_{}_{n}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).expect("create temp test dir");
            Self(path)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn example(name: &str) -> Value {
        let examples: Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/engine-ipc/v1.json"
        ))
        .expect("shared examples");
        if name == "compatible" {
            let personal: Value = serde_json::from_str(include_str!(
                "../../tests/integration/fixtures/personal_voice_names_v1.json"
            ))
            .expect("personal voice examples");
            return personal["hello"]["response"].clone();
        }
        examples[name].clone()
    }

    fn requests(input: impl AsRef<[u8]>) -> Cursor<Vec<u8>> {
        let mut wire = format!("{}\n", example("hello")).into_bytes();
        for (index, line) in input.as_ref().split(|b| *b == b'\n').enumerate() {
            if !line.is_empty() {
                write!(wire, "{{\"id\":{},\"req\":", index + 2).expect("envelope");
                wire.extend_from_slice(line);
                wire.extend_from_slice(b"}\n");
            }
        }
        Cursor::new(wire)
    }

    /// [TC-FFI-021]
    #[test]
    fn sonlo_engine_v1_examples_match_devices_session_and_control_replies() {
        for (commands, replies) in [
            (vec!["devices", "down"], vec!["snapshot", "failure"]),
            (vec!["start", "down"], vec!["started", "ok"]),
        ] {
            let engine = FakeEngine::new();
            let out = SharedBuffer::new();
            let input = ["hello", commands[0], commands[1]].map(|key| example(key).to_string());
            run_session_loop(&engine, Cursor::new(input.join("\n")), out.clone());
            let lines = out.json_lines();
            assert_eq!(lines[0], example("compatible"));
            assert_eq!(lines[1], example(replies[0]));
            assert_eq!(lines[2], example(replies[1]));
        }
    }

    /// [TC-FFI-022]
    #[test]
    fn sonlo_engine_unnegotiated_or_invalid_requests_never_reach_engine() {
        for input in [
            r#"{"cmd":"start","api_key":"private","target_lang":"en"}"#,
            r#"{"id":1,"req":{"cmd":"devices"}}"#,
            r#"{"id":1,"req":{"cmd":"hello","version":2}}"#,
            r#"{"id":0,"req":{"cmd":"hello","version":1}}"#,
            r#"{"id":1,"req":{"cmd":"hello","version":1},"pcm":[]}"#,
            r#"{"id":1,"req":{"cmd":"hello","version":1,"pcm":[]}}"#,
        ] {
            let engine = FakeEngine::new();
            let out = SharedBuffer::new();
            let wire = format!("{input}\n{}", example("start"));
            run_session_loop(&engine, Cursor::new(wire), out.clone());
            assert!(engine.calls().is_empty());
            assert!(!out.contents().contains("private"));
            assert!(out.contents().contains("failure"));
        }
        let engine = FakeEngine::new();
        let out = SharedBuffer::new();
        let wire = format!(
            "{}\n{}\n{}\n{}",
            example("hello"),
            example("devices"),
            example("start"),
            r#"{"id":1,"req":{"cmd":"down"}}"#
        );
        run_session_loop(&engine, Cursor::new(wire), out.clone());
        assert_eq!(engine.calls(), vec![EngineCall::Devices]);
        assert_eq!(out.json_lines()[1], example("snapshot"));
    }

    /// [TC-FFI-023]
    #[test]
    fn sonlo_engine_repeated_hello_preserves_screen_lock_before_stop() {
        let engine = FakeEngine::new();
        let out = SharedBuffer::new();
        let wire = [
            example("hello"),
            example("start"),
            example("down"),
            json!({"id":4,"req":{"cmd":"hello","version":1}}),
            json!({"id":5,"req":{"cmd":"lock"}}),
        ]
        .map(|line| line.to_string())
        .join("\n");
        run_session_loop(&engine, Cursor::new(wire), out.clone());
        assert_eq!(
            engine.calls(),
            vec![
                EngineCall::Start,
                EngineCall::Down,
                EngineCall::Lock,
                EngineCall::Stop
            ]
        );
        assert_eq!(
            out.json_lines(),
            vec![
                example("compatible"),
                example("started"),
                example("ok"),
                json!({"id":4,"reply":{"failure":"engine_incompatible"}}),
                json!({"ScreenLockReleased": {"state": "Ready"}}),
                json!({"SessionStopped": {"turns_completed": 1}}),
                json!({"id":5,"reply":{"ok":{}}}),
            ]
        );
    }

    /// [TC-FFI-012]
    #[test]
    fn sonlo_engine_devices_command_returns_device_snapshot_json() {
        let engine = NativeAppEngine::new().expect("create NativeAppEngine");
        let expected = engine.inspect_devices().expect("inspect_devices");
        let out = SharedBuffer::new();

        run_session_loop(
            &engine,
            requests(b"{\"cmd\":\"devices\"}\n".as_slice()),
            out.clone(),
        );

        let lines = out.json_lines();
        assert_eq!(lines[0], example("compatible"));
        let lines = &lines[1..];
        assert_eq!(lines.len(), 1, "expected exactly one JSON response line");
        assert_eq!(lines[0]["id"], 2);
        let devices_value = lines[0]["reply"]
            .get("devices")
            .expect("response must have `devices` key");
        let parsed: FfiDeviceSnapshot =
            serde_json::from_value(devices_value.clone()).expect("valid FfiDeviceSnapshot JSON");
        assert_eq!(parsed.platform, expected.platform);
        assert_eq!(parsed.aec_capability, expected.aec_capability);
        assert_eq!(parsed.virtual_mic_ready, expected.virtual_mic_ready);
    }

    /// [TC-FFI-024]
    #[test]
    fn helper_uid_invalid_requests_recover_without_substitution() {
        let engine = FakeEngine::new();
        let out = SharedBuffer::new();
        let mut commands = String::new();
        for (uid, name) in [
            (" ", None),
            ("B", Some("USB")),
            ("B", Some("")),
            (" B ", None),
        ] {
            commands.push_str(&json!({"cmd":"start","api_key":"test","target_lang":"en","input_device":name,"input_device_uid":uid}).to_string());
            commands.push(char::from(10));
        }
        run_session_loop(&engine, requests(commands.as_bytes()), out.clone());
        assert_eq!(engine.started_configs().len(), 1);
        assert_eq!(
            engine.started_configs()[0].input_device_uid.as_deref(),
            Some(" B ")
        );
        assert_eq!(
            out.json_lines()[1..4],
            [
                json!({"id":2,"reply":{"failure":"invalid_config"}}),
                json!({"id":3,"reply":{"failure":"invalid_config"}}),
                json!({"id":4,"reply":{"failure":"invalid_config"}})
            ]
        );
    }

    /// [TC-FFI-019]
    #[test]
    fn sonlo_engine_unknown_fields_on_unit_commands_emit_invalid_command() {
        let engine = FakeEngine::new();
        let out = SharedBuffer::new();
        let input = concat!(
            "{\"cmd\":\"stop\",\"extra\":1}\n",
            "{\"cmd\":\"down\",\"extra\":1}\n",
            "{\"cmd\":\"lock\",\"extra\":1}\n",
            "{\"cmd\":\"devices\",\"extra\":1}\n",
            "{\"cmd\":\"down\"}\n",
        );

        run_session_loop(&engine, requests(input), out.clone());

        assert_eq!(
            out.json_lines(),
            vec![
                example("compatible"),
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"id":6,"reply":{"failure":"not_running"}}),
            ]
        );
        assert_eq!(engine.calls(), vec![EngineCall::Down]);
    }

    /// [TC-FFI-020]
    #[test]
    fn sonlo_engine_oversized_command_line_is_rejected_and_recovers() {
        let engine = FakeEngine::new();
        let out = SharedBuffer::new();
        let start = json!({
            "cmd": "start",
            "api_key": "k",
            "target_lang": "en",
            "input_device": "x".repeat(70 * 1024),
        });
        let input = format!("{start}\n{{\"cmd\":\"up\"}}\n");

        run_session_loop(&engine, requests(input.as_bytes()), out.clone());

        assert_eq!(
            out.json_lines(),
            vec![
                example("compatible"),
                json!({"failure": "invalid_command"}),
                json!({"id":3,"reply":{"failure":"not_running"}}),
            ]
        );
        assert_eq!(engine.calls(), vec![EngineCall::Up]);
    }

    /// [TC-FFI-019]
    #[test]
    fn offline_start_requires_explicit_boolean_consent() {
        for pipeline in ["live-prompt", "live-translate"] {
            for voice in [None, Some("Kore")] {
                for value in [
                    None,
                    Some(json!(false)),
                    Some(json!(true)),
                    Some(json!(1)),
                    Some(json!("true")),
                    Some(json!(null)),
                ] {
                    let engine = FakeEngine::new();
                    let mut input = json!({"cmd":"start","api_key":"fixture","target_lang":"en","pipeline":pipeline,"voice_name":voice});
                    if let Some(v) = &value {
                        input["allow_offline_passthrough"] = v.clone();
                    }
                    run_session_loop(&engine, requests(input.to_string()), SharedBuffer::new());
                    let configs = engine.started_configs();
                    if value.as_ref().is_some_and(|v| !v.is_boolean()) {
                        assert!(configs.is_empty());
                    } else {
                        assert_eq!(configs.len(), 1);
                        assert_eq!(
                            serde_json::to_value(&configs[0]).unwrap()["allow_offline_passthrough"],
                            json!(value == Some(json!(true)))
                        );
                    }
                }
            }
        }
    }

    /// [TC-FFI-030]
    #[test]
    fn ptt_timing_helper_accepts_raw_down_and_rejects_other_clock_fields() {
        let engine = FakeEngine::new();
        let out = SharedBuffer::new();
        let input = concat!(
            "{\"cmd\":\"down\",\"t0_uptime_raw_ns\":12345}\n",
            "{\"cmd\":\"down\",\"t0_ns\":12345}\n",
            "{\"cmd\":\"down\"}\n",
        );
        run_session_loop(&engine, requests(input), out.clone());
        assert_eq!(engine.calls(), vec![EngineCall::Down, EngineCall::Down]);
        assert_eq!(
            out.json_lines(),
            vec![
                example("compatible"),
                json!({"id":2,"reply":{"failure":"not_running"}}),
                json!({"failure":"invalid_command"}),
                json!({"id":4,"reply":{"failure":"not_running"}}),
            ]
        );
    }

    /// [TC-FFI-021] The helper preserves explicit backup consent.
    #[test]
    fn sonlo_engine_backup_reaches_session_config() {
        let engine = FakeEngine::new();
        let input = r#"{"cmd":"start","api_key":"fixture","target_lang":"en","pipeline":"live-translate","backup_pipeline":"live-prompt"}"#;
        run_session_loop(&engine, requests(input), SharedBuffer::new());
        let configs = engine.started_configs();
        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0].backup_pipeline.as_deref(), Some("live-prompt"));
    }

    /// [TC-FFI-018]
    #[test]
    fn sonlo_engine_explicit_pipeline_reaches_session_config() {
        for pipeline in ["live-prompt", "live-translate"] {
            let engine = FakeEngine::new();
            let input = format!(
                r#"{{"cmd":"start","api_key":"test-key","target_lang":"en","pipeline":"{pipeline}","voice_name":"Novel"}}"#
            );
            run_session_loop(&engine, requests(input), SharedBuffer::new());
            let configs = engine.started_configs();
            assert_eq!(configs.len(), 1);
            assert_eq!(configs[0].pipeline.as_deref(), Some(pipeline));
            assert_eq!(configs[0].voice_name.as_deref(), Some("Novel"));
        }
    }

    /// [TC-FFI-013]
    #[test]
    fn sonlo_engine_start_configures_real_gemini_and_streams_externally_tagged_events() {
        let engine = FakeEngine::new().with_start_events(vec![
            FfiAppEvent::SessionReady {
                target_lang: "en".into(),
                route: "virtual_mic".into(),
                aec_status: "VoiceProcessingIO".into(),
                confirmed: None,
            },
            FfiAppEvent::StateChanged {
                state: TransportState::Ready,
                state_label: "READY".into(),
                target_lang: "en".into(),
            },
            FfiAppEvent::TranscriptUpdate {
                turn_gen: 1,
                is_input: false,
                text: "Hello world".into(),
                language_code: Some("en".into()),
                finished: true,
            },
            FfiAppEvent::TurnCompleted {
                turn_gen: 1,
                turns_completed: 1,
            },
        ]);
        let input = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"secret-gemini-key-999\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"down\"}\n",
            "{\"cmd\":\"up\"}\n",
            "{\"cmd\":\"stop\"}\n"
        );
        let out = SharedBuffer::new();

        run_session_loop(&engine, requests(input.as_bytes()), out.clone());

        assert_eq!(
            engine.calls(),
            vec![
                EngineCall::Start,
                EngineCall::Down,
                EngineCall::Up,
                EngineCall::Stop
            ]
        );
        assert_eq!(engine.started_keys(), vec!["secret-gemini-key-999"]);
        let configs = engine.started_configs();
        assert_eq!(configs.len(), 1);
        assert_eq!(
            configs[0],
            FfiSessionConfig {
                personal_voice: None,
                allow_offline_passthrough: false,
                voice_name: None,
                pipeline: None,
                backup_pipeline: None,
                system_prompt: None,
                terms_prompt: None,
                provider: "gemini".into(),
                model: None,
                endpoint_url: None,
                target_lang: "en".into(),
                source_lang: None,
                input_device_uid: None,
                input_device: None,
                aec_mode: "auto".into(),
                monitor_speakers: false,
                mock_local: false,
            }
        );

        let raw_stdout = out.contents();
        assert!(
            !raw_stdout.contains("secret-gemini-key-999"),
            "stdout must never leak API key: {raw_stdout}"
        );
        let lines = out.json_lines();
        assert_eq!(lines[5], json!({"id":2,"reply":{"started":{}}}));
        for (index, id) in [(6, 3), (7, 4), (9, 5)] {
            assert_eq!(lines[index], json!({"id":id,"reply":{"ok":{}}}));
        }
        let lines: Vec<_> = lines
            .into_iter()
            .filter(|v| v.get("id").is_none())
            .collect();
        assert_eq!(lines.len(), 5, "expected 4 start events + SessionStopped");
        assert!(lines[0].get("SessionReady").is_some());
        assert!(lines[1].get("StateChanged").is_some());
        assert!(lines[2].get("TranscriptUpdate").is_some());
        assert!(lines[3].get("TurnCompleted").is_some());
        assert_eq!(lines[4], json!({"SessionStopped": {"turns_completed": 1}}));
        for line in lines {
            let _: FfiAppEvent = serde_json::from_value(line)
                .expect("every event line must deserialize as externally tagged FfiAppEvent");
        }

        let engine_with_mic = FakeEngine::new();
        let input_with_mic = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k2\",\"target_lang\":\"ja\",\"input_device\":\"USB Studio Mic\",\"monitor_speakers\":true}\n",
            "{\"cmd\":\"stop\"}\n"
        );
        run_session_loop(
            &engine_with_mic,
            requests(input_with_mic.as_bytes()),
            SharedBuffer::new(),
        );
        let mic_cfg = &engine_with_mic.started_configs()[0];
        assert_eq!(mic_cfg.target_lang, "ja");
        assert_eq!(mic_cfg.input_device.as_deref(), Some("USB Studio Mic"));
        assert!(mic_cfg.monitor_speakers);
        assert_eq!(mic_cfg.provider, "gemini");
        assert_eq!(mic_cfg.aec_mode, "auto");
        assert!(!mic_cfg.mock_local);

        let engine_blank_mic = FakeEngine::new();
        let input_blank_mic = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k3\",\"target_lang\":\"en\",\"input_device\":\"   \",\"monitor_speakers\":false}\n",
            "{\"cmd\":\"stop\"}\n"
        );
        run_session_loop(
            &engine_blank_mic,
            requests(input_blank_mic.as_bytes()),
            SharedBuffer::new(),
        );
        assert_eq!(engine_blank_mic.started_configs()[0].input_device, None);

        let cmd = HelperCommand::Start {
            personal_voice: None,
            api_key: Zeroizing::new("debug-secret-key".into()),
            allow_offline_passthrough: false,
            voice_name: None,
            pipeline: Some("live-translate".into()),
            backup_pipeline: None,
            target_lang: "en".into(),
            input_device_uid: None,
            input_device: None,
            monitor_speakers: false,
        };
        let rendered = format!("{cmd:?}");
        assert!(!rendered.contains("debug-secret-key"));
        assert!(rendered.contains("<redacted>"));
    }

    /// [TC-FFI-014]
    #[test]
    fn sonlo_engine_command_failures_and_invalid_input_emit_safe_codes_without_secrets() {
        let engine = NativeAppEngine::new().expect("create NativeAppEngine");
        let mut raw_input = Vec::new();
        raw_input.extend_from_slice(b"{\"cmd\":\"start\",\"api_key\":\"LEAK_ME_MALFORMED\"\n");
        raw_input.extend_from_slice(b"{\"cmd\":\"unknown_op\"}\n");
        raw_input.extend_from_slice(
            b"{\"cmd\":\"start\",\"api_key\":\"LEAK_ME_EXTRA\",\"target_lang\":\"en\",\"endpoint_url\":\"ws://evil\"}\n",
        );
        raw_input.extend_from_slice(b"\xff\xfeLEAK_ME_UTF8\n");
        raw_input.extend_from_slice(b"{\"cmd\":\"down\"}\n");
        raw_input.extend_from_slice(b"{\"cmd\":\"up\"}\n");
        raw_input.extend_from_slice(
            b"{\"cmd\":\"start\",\"api_key\":\"   \",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
        );
        raw_input.extend_from_slice(
            b"{\"cmd\":\"start\",\"api_key\":\"LEAK_ME_LANG\",\"target_lang\":\"xx-invalid\",\"input_device\":null,\"monitor_speakers\":false}\n",
        );

        let out = SharedBuffer::new();
        run_session_loop(&engine, requests(raw_input.as_slice()), out.clone());

        let raw_stdout = out.contents();
        for forbidden in ["LEAK_ME_", "ws://evil", "xx-invalid"] {
            assert!(
                !raw_stdout.contains(forbidden),
                "stdout leaked `{forbidden}`: {raw_stdout}"
            );
        }
        let lines = out.json_lines();
        assert_eq!(
            lines,
            vec![
                example("compatible"),
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"failure": "invalid_command"}),
                json!({"id":6,"reply":{"failure":"not_running"}}),
                json!({"id":7,"reply":{"failure":"not_running"}}),
                json!({"id":8,"reply":{"failure":"invalid_config"}}),
                json!({"id":9,"reply":{"failure":"invalid_config"}}),
            ]
        );

        let fake = FakeEngine::new();
        *fake.devices_result.lock().expect("devices lock") =
            Err(FfiError::Audio("device error secret_token_555".into()));
        *fake.down_error.lock().expect("down lock") =
            Some(FfiError::Runtime("runtime secret_token_666".into()));
        let fake_out = SharedBuffer::new();
        run_session_loop(
            &fake,
            requests(b"{\"cmd\":\"devices\"}\n{\"cmd\":\"down\"}\n".as_slice()),
            fake_out.clone(),
        );
        let fake_raw = fake_out.contents();
        assert!(!fake_raw.contains("secret_token_"));
        assert_eq!(
            fake_out.json_lines(),
            vec![
                example("compatible"),
                json!({"id":2,"reply":{"failure":"audio_error"}}),
                json!({"id":3,"reply":{"failure":"runtime_error"}}),
            ]
        );
    }

    /// [TC-FFI-015]
    #[test]
    fn sonlo_engine_event_sanitization_genericizes_error_and_connection_messages() {
        let engine = FakeEngine::new().with_start_events(vec![
            FfiAppEvent::Error {
                message: "wss://api.example.com?key=TOP_SECRET_ABC failed".into(),
            },
            FfiAppEvent::ConnectionStatus {
                degraded: true,
                message: "HTTP 401 Bearer TOP_SECRET_DEF".into(),
            },
            FfiAppEvent::ConnectionStatus {
                degraded: false,
                message: "internal detail TOP_SECRET_GHI".into(),
            },
            FfiAppEvent::TranscriptUpdate {
                turn_gen: 2,
                is_input: true,
                text: "preserved transcript".into(),
                language_code: Some("zh-CN".into()),
                finished: false,
            },
        ]);
        let input = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"TOP_SECRET_KEY\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"stop\"}\n"
        );
        let out = SharedBuffer::new();

        run_session_loop(&engine, requests(input.as_bytes()), out.clone());

        let raw = out.contents();
        for forbidden in [
            "TOP_SECRET_",
            "api.example.com",
            "HTTP 401",
            "internal detail",
        ] {
            assert!(
                !raw.contains(forbidden),
                "sanitized event stdout leaked `{forbidden}`: {raw}"
            );
        }
        let lines = out.json_lines();
        let lines = &lines[1..];
        assert_eq!(lines[0], json!({"Error": {"message": "session_error"}}));
        assert_eq!(
            lines[1],
            json!({"ConnectionStatus": {"degraded": true, "message": "connection_degraded"}})
        );
        assert_eq!(
            lines[2],
            json!({"ConnectionStatus": {"degraded": false, "message": "reconnected"}})
        );
        assert_eq!(
            lines[3],
            json!({
                "TranscriptUpdate": {
                    "turn_gen": 2,
                    "is_input": true,
                    "text": "preserved transcript",
                    "language_code": "zh-CN",
                    "finished": false
                }
            })
        );
        assert_eq!(
            sanitize_event(FfiAppEvent::Error {
                message: "secret".into()
            }),
            FfiAppEvent::Error {
                message: "session_error".into()
            }
        );
    }

    /// [TC-FFI-016]
    #[test]
    fn sonlo_engine_enforces_single_session_and_terminates_on_lock_stop_and_eof() {
        let mut natural_engine = FakeEngine::new();
        natural_engine.natural_exit_on_start = true;
        let double_start = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k1\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"start\",\"api_key\":\"k2\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n"
        );
        let double_out = SharedBuffer::new();
        run_session_loop(
            &natural_engine,
            requests(double_start.as_bytes()),
            double_out.clone(),
        );
        assert_eq!(
            natural_engine.started_configs().len(),
            1,
            "second start in same process must not invoke start_session again"
        );
        assert_eq!(
            double_out.json_lines(),
            vec![
                example("compatible"),
                json!({"SessionStopped": {"turns_completed": 0}}),
                example("started"),
                json!({"id":3,"reply":{"failure":"already_running"}}),
            ]
        );

        let lock_engine = FakeEngine::new();
        let lock_input = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k1\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"down\"}\n",
            "{\"cmd\":\"lock\"}\n",
            "{\"cmd\":\"down\"}\n"
        );
        let lock_out = SharedBuffer::new();
        run_session_loop(
            &lock_engine,
            requests(lock_input.as_bytes()),
            lock_out.clone(),
        );
        assert_eq!(
            lock_engine.calls(),
            vec![
                EngineCall::Start,
                EngineCall::Down,
                EngineCall::Lock,
                EngineCall::Stop
            ]
        );
        let lock_events = lock_out.json_lines();
        assert_eq!(
            lock_events,
            vec![
                example("compatible"),
                example("started"),
                example("ok"),
                json!({"ScreenLockReleased": {"state": "Ready"}}),
                json!({"SessionStopped": {"turns_completed": 1}}),
                json!({"id":4,"reply":{"ok":{}}}),
            ]
        );

        let stop_engine = FakeEngine::new();
        let stop_input = concat!(
            "{\"cmd\":\"start\",\"api_key\":\"k1\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n",
            "{\"cmd\":\"stop\"}\n",
            "{\"cmd\":\"down\"}\n"
        );
        let stop_out = SharedBuffer::new();
        run_session_loop(
            &stop_engine,
            requests(stop_input.as_bytes()),
            stop_out.clone(),
        );
        assert_eq!(
            stop_engine.calls(),
            vec![EngineCall::Start, EngineCall::Stop]
        );
        assert_eq!(
            stop_out.json_lines(),
            vec![
                example("compatible"),
                example("started"),
                json!({"SessionStopped": {"turns_completed": 1}}),
                example("ok"),
            ]
        );

        let eof_engine = FakeEngine::new();
        let eof_input = "{\"cmd\":\"start\",\"api_key\":\"k1\",\"target_lang\":\"en\",\"input_device\":null,\"monitor_speakers\":false}\n";
        let eof_out = SharedBuffer::new();
        run_session_loop(&eof_engine, requests(eof_input.as_bytes()), eof_out.clone());
        assert_eq!(
            eof_engine.calls(),
            vec![EngineCall::Start, EngineCall::Stop]
        );
        assert_eq!(
            eof_out.json_lines(),
            vec![
                example("compatible"),
                example("started"),
                json!({"SessionStopped": {"turns_completed": 1}}),
            ]
        );

        for idle_cmd in ["{\"cmd\":\"stop\"}\n", "{\"cmd\":\"lock\"}\n"] {
            let idle_engine = FakeEngine::new();
            let idle_out = SharedBuffer::new();
            run_session_loop(
                &idle_engine,
                requests(idle_cmd.as_bytes()),
                idle_out.clone(),
            );
            assert_eq!(
                idle_out.json_lines(),
                vec![example("compatible"), json!({"id":2,"reply":{"ok":{}}})],
                "idle shutdown command `{idle_cmd}` should not emit failure"
            );
        }
    }

    /// [TC-FFI-017]
    #[test]
    fn sonlo_engine_manifest_resolution_supports_bundle_sibling_and_repo_ancestors() {
        let bundle_dir = TempDirGuard::new("bundle");
        let bundle_exe = bundle_dir.0.join("Sonlo.app/Contents/MacOS/sonlo-engine");
        let bundle_manifest = bundle_dir
            .0
            .join("Sonlo.app/Contents/Resources/device-manifest.json");
        std::fs::create_dir_all(bundle_exe.parent().expect("bundle macos dir"))
            .expect("create macos dir");
        std::fs::create_dir_all(bundle_manifest.parent().expect("bundle resources dir"))
            .expect("create resources dir");
        std::fs::write(&bundle_manifest, "{}").expect("write bundle manifest");
        assert_eq!(
            resolve_manifest_path_near_exe(&bundle_exe).as_deref(),
            Some(bundle_manifest.as_path())
        );

        let sibling_dir = TempDirGuard::new("sibling");
        let sibling_exe = sibling_dir.0.join("sonlo-engine");
        let sibling_manifest = sibling_dir.0.join("device-manifest.json");
        std::fs::write(&sibling_manifest, "{}").expect("write sibling manifest");
        assert_eq!(
            resolve_manifest_path_near_exe(&sibling_exe).as_deref(),
            Some(sibling_manifest.as_path())
        );

        let repo_dir = TempDirGuard::new("repo");
        let repo_exe = repo_dir.0.join("target/debug/sonlo-engine");
        let repo_manifest = repo_dir
            .0
            .join("drivers/macos-blackhole/generated/device-manifest.json");
        std::fs::create_dir_all(repo_exe.parent().expect("target dir")).expect("create target dir");
        std::fs::create_dir_all(repo_manifest.parent().expect("manifest dir"))
            .expect("create manifest dir");
        std::fs::write(&repo_manifest, "{}").expect("write repo manifest");
        assert_eq!(
            resolve_manifest_path_near_exe(&repo_exe).as_deref(),
            Some(repo_manifest.as_path())
        );

        let empty_dir = TempDirGuard::new("empty");
        let empty_exe = empty_dir.0.join("sonlo-engine");
        assert_eq!(resolve_manifest_path_near_exe(&empty_exe), None);
    }

    /// [TC-FFI-021]
    #[test]
    fn diagnostics_helper_writes_private_frames_and_redacts_commands() {
        use sonlo_ffi::{FfiDiagnostic, RuntimeCategory};
        let out = SharedBuffer::new();
        let sink = StdoutEventSink {
            writer: Arc::new(JsonLineWriter::new(out.clone())),
            pending: Mutex::new(None),
            starting: Mutex::new(None),
            through_turn: AtomicU64::new(0),
        };
        sink.on_diagnostic(FfiDiagnostic::AudioHealth {
            dropped_frames: Some(3),
            render_errors: Some(0),
            output_underruns: 2,
        });
        sink.on_diagnostic(FfiDiagnostic::RuntimeError(RuntimeCategory::Audio));
        sink.on_event(FfiAppEvent::Error {
            message: "CANARY".into(),
        });
        assert_eq!(
            out.json_lines(),
            vec![
                json!({"audio_health":{"dropped_frames":3,"render_errors":0,"output_underruns":2}}),
                json!({"runtime_error":"audio"}),
                json!({"Error":{"message":"session_error"}})
            ]
        );
        let cmd: HelperCommand = serde_json::from_value(json!({"cmd":"start","api_key":"CANARY","target_lang":"CANARY","input_device":"CANARY","voice_name":"CANARY"})).unwrap();
        assert!(!format!("{cmd:?}").contains("CANARY"));
    }

    /// [TC-FFI-057] Secret-bearing commands never expose credential contents.
    #[test]
    fn personal_voice_command_debug_redacts_both_keys() {
        for request in [
            json!({"cmd":"personal_voice_rename","profile_id":"abc","expected_revision":"ab".repeat(32),"display_name":"NAME_CANARY","profile_key":"PROFILE_CANARY"}),
            json!({"cmd":"personal_voice_catalog","profile_key":"PROFILE_CANARY"}),
            json!({"cmd":"personal_voice_delete_named","profile_id":"abc","expected_revision":"ab".repeat(32),"profile_key":"PROFILE_CANARY"}),
            json!({"cmd":"start","api_key":"API_CANARY","target_lang":"en","personal_voice":{"profile_id":"abc","profile_version":1,"step_ms":160,"profile_key":"PROFILE_CANARY"}}),
            json!({"cmd":"personal_voice_extract","task_id":"a","consent_confirmed":true,"profile_key":"PROFILE_CANARY"}),
            json!({"cmd":"personal_voice_preview","task_id":"b","profile_id":"abc","profile_version":1,"step_ms":160,"sample_id":"en","profile_key":"PROFILE_CANARY"}),
        ] {
            let command: HelperCommand = serde_json::from_value(request).unwrap();
            assert!(!format!("{command:?}").contains("CANARY"));
        }
    }
}
