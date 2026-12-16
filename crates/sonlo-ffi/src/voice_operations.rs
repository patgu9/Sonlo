//! Local voice operations. Only identifiers and metadata cross the JSON boundary.
use crate::{FfiError, FfiPersonalVoiceConfig, FfiVoiceProfileSummary, FfiVoiceRuntimeStatus};
use sonlo_runtime::{
    profile::{
        default_profile_store_root, managed_task_wav_path, model_revision_hash,
        validate_and_select_clean_10s, LeaseError, OperationLease, ProfileError, ProfileKey,
        ProfileRef, ProfileStore, ProfileSummary, RecordingQcRejection, TempRecordingGuard,
    },
    voice_stage::StepTier,
    xvc::{
        extract_features_with_transport, render_preview_with_transport, resolve_and_verify,
        Cancellation, PreparationError, RuntimeCompatibility, SetupError, VerifiedRuntime,
        VoiceSource, WorkerSupervisor,
    },
    PersonalVoiceLaunch,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::Zeroizing;

fn invalid() -> FfiError {
    FfiError::InvalidConfig("personal_voice".into())
}
fn storage(_: ProfileError) -> FfiError {
    FfiError::Runtime("profile_failed".into())
}
fn busy(e: &LeaseError) -> FfiError {
    match e {
        LeaseError::Io(_) => FfiError::Runtime("lease_failed".into()),
        _ => FfiError::AlreadyRunning,
    }
}
pub fn profile_root(dir: Option<&Path>) -> Result<PathBuf, FfiError> {
    dir.map_or_else(
        || default_profile_store_root().map_err(storage),
        |p| Ok(p.to_owned()),
    )
}
pub(crate) fn personal_launch(
    config: &FfiPersonalVoiceConfig,
    key: ProfileKey,
) -> Result<PersonalVoiceLaunch, FfiError> {
    let tier = match config.step_ms {
        160 => StepTier::LowLatency160,
        200 => StepTier::Steady200,
        _ => return Err(invalid()),
    };
    let id = config.profile_id.parse().map_err(|_| invalid())?;
    Ok(PersonalVoiceLaunch {
        runtime_dir: config.runtime_dir.as_ref().map(PathBuf::from),
        tier,
        profile_ref: ProfileRef {
            id,
            format_version: config.profile_version,
        },
        profile_key: key,
        profile_store_root: profile_root(config.profile_dir.as_deref().map(Path::new))?,
    })
}
pub(crate) fn session_lease(
    launch: Option<&PersonalVoiceLaunch>,
) -> Result<OperationLease, FfiError> {
    let root = profile_root(launch.map(|p| p.profile_store_root.as_path()))?;
    OperationLease::acquire_session(&root.join("leases"), launch.map(|p| p.profile_ref.id))
        .map_err(|e| busy(&e))
}
impl From<ProfileSummary> for FfiVoiceProfileSummary {
    fn from(p: ProfileSummary) -> Self {
        Self {
            id: p.id,
            format_version: p.format_version,
            created_at_unix: p.created_at_unix,
        }
    }
}
pub fn list_personal_voices(
    profile_dir: Option<&Path>,
) -> Result<Vec<FfiVoiceProfileSummary>, FfiError> {
    Ok(ProfileStore::new(profile_root(profile_dir)?)
        .list()
        .map_err(storage)?
        .into_iter()
        .map(Into::into)
        .collect())
}
fn setup_code(error: &SetupError) -> &'static str {
    match error {
        SetupError::Io(_) => "runtime_unavailable",
        SetupError::Manifest => "invalid_manifest",
        SetupError::Incompatible => "incompatible_runtime",
        SetupError::Path => "invalid_runtime_path",
        SetupError::Interpreter => "invalid_interpreter",
        SetupError::Size => "size_mismatch",
        SetupError::Checksum => "checksum_mismatch",
    }
}
pub fn check_personal_voice_runtime(dir: Option<&Path>) -> FfiVoiceRuntimeStatus {
    let expected = dir.map_or_else(
        || {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join("Library/Application Support/Sonlo/xvc")
        },
        Path::to_owned,
    );
    let error_code = resolve_and_verify(dir).err().map(|e| setup_code(&e).into());
    FfiVoiceRuntimeStatus {
        ready: error_code.is_none(),
        model_version: error_code
            .is_none()
            .then(|| RuntimeCompatibility::MODEL_VERSION.into()),
        error_code,
        expected_dir: expected.display().to_string(),
    }
}
pub fn delete_personal_voice(profile_id: &str, profile_dir: Option<&Path>) -> Result<(), FfiError> {
    let root = profile_root(profile_dir)?;
    let id = profile_id.parse().map_err(|_| invalid())?;
    let _lease = OperationLease::acquire_delete(&root.join("leases"), id).map_err(|e| busy(&e))?;
    remove_previews(&root.join("tasks"), profile_id)
        .map_err(|_| FfiError::Runtime("preview_failed".into()))?;
    ProfileStore::new(root).delete(id).map_err(storage)
}

fn remove_previews(tasks: &Path, id: &str) -> std::io::Result<()> {
    match tasks.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(m) if m.is_dir() => {}
        _ => return Err(std::io::ErrorKind::InvalidInput.into()),
    }
    for entry in fs::read_dir(tasks)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        let marker = dir.join(format!(".preview-{id}"));
        if marker.try_exists()? {
            let wav = dir.join("preview.wav");
            if wav.try_exists()? {
                fs::remove_file(wav)?;
            }
            fs::remove_file(marker)?;
            let _ = fs::remove_dir(dir);
        }
    }
    Ok(())
}

type TaskResult<T> = Result<T, &'static str>;
fn qc_code(error: RecordingQcRejection) -> &'static str {
    use RecordingQcRejection::{
        ClippingDetected, ConsentRequired, ExcessiveNoise, InsufficientSpeech, NoCleanSegment,
        OverlappingSpeakers, TooLong, TooShort,
    };
    match error {
        ConsentRequired => "consent_required",
        TooShort { .. } => "too_short",
        TooLong { .. } => "too_long",
        ClippingDetected => "clipping_detected",
        ExcessiveNoise => "excessive_noise",
        InsufficientSpeech => "insufficient_speech",
        OverlappingSpeakers => "overlapping_speakers",
        NoCleanSegment => "no_clean_segment",
    }
}
fn local_lease(root: &Path) -> TaskResult<OperationLease> {
    OperationLease::acquire_local_task(&root.join("leases")).map_err(|e| match e {
        LeaseError::Io(_) => "lease_failed",
        _ => "session_active",
    })
}

const PCM16_MONO_24K: [u8; 16] = [1, 0, 1, 0, 192, 93, 0, 0, 128, 187, 0, 0, 2, 0, 16, 0];

// Read from the unlinked recording handle. Accept padded RIFF chunks, mono PCM16 at 24 kHz.
fn read_wav(file: File) -> TaskResult<Zeroizing<Vec<i16>>> {
    const LIMIT: u64 = 2 * 1024 * 1024;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "invalid_wav")?;
    if bytes.len() as u64 > LIMIT
        || bytes.len() < 12
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
    {
        return Err("invalid_wav");
    }
    let mut rest = &bytes[12..];
    let mut format = false;
    let mut data = None;
    while rest.len() >= 8 {
        let size = u32::from_le_bytes(rest[4..8].try_into().map_err(|_| "invalid_wav")?) as usize;
        let chunk = rest.get(8..8 + size).ok_or("invalid_wav")?;
        match &rest[..4] {
            b"fmt " if chunk.len() >= 16 => {
                format = chunk[..16] == PCM16_MONO_24K;
            }
            b"data" if data.is_none() => data = Some(chunk),
            _ => {}
        }
        rest = rest.get(8 + size + size % 2..).ok_or("invalid_wav")?;
    }
    let data = data
        .filter(|d| format && !d.is_empty() && d.len() % 2 == 0)
        .ok_or("invalid_wav")?;
    Ok(Zeroizing::new(
        data.chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect(),
    ))
}
async fn cancellable<T>(
    cancel: &Cancellation,
    work: impl std::future::Future<Output = Result<T, PreparationError>>,
) -> TaskResult<T> {
    let cancelled = async {
        while !cancel.is_cancelled() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let result = tokio::select! {
        biased;
        () = cancelled => return Err("cancelled"),
        result = tokio::time::timeout(Duration::from_secs(30), work) => result.map_err(|_|"timeout")?,
    };
    result.map_err(|e| match e {
        PreparationError::Quality(q) => qc_code(q),
        PreparationError::Profile(_) => "profile_failed",
        PreparationError::Setup(e) => setup_code(&e),
        PreparationError::Timeout => "timeout",
        PreparationError::Cancelled => "cancelled",
        PreparationError::Worker(_) => "worker_failed",
    })
}
async fn worker(
    dir: Option<&Path>,
    cancel: &Cancellation,
) -> TaskResult<(VerifiedRuntime, WorkerSupervisor)> {
    let dir = dir.map(Path::to_owned);
    let runtime = cancellable(cancel, async move {
        Ok(
            tokio::task::spawn_blocking(move || resolve_and_verify(dir.as_deref()))
                .await
                .map_err(|_| SetupError::Manifest)??,
        )
    })
    .await?;
    let worker = WorkerSupervisor::spawn(&runtime, &[]).map_err(|_| "worker_failed")?;
    Ok((runtime, worker))
}
pub async fn extract_personal_voice(
    mut guard: TempRecordingGuard,
    consent: bool,
    secret: &Zeroizing<String>,
    runtime_dir: Option<&Path>,
    root: &Path,
    cancel: &Cancellation,
) -> TaskResult<FfiVoiceProfileSummary> {
    let _lease = local_lease(root)?;
    if cancel.is_cancelled() {
        return Err("cancelled");
    }
    if !consent {
        return Err("consent_required");
    }
    let key = ProfileKey::from_base64(secret).map_err(|_| "invalid_key")?;
    let file = guard.open_and_unlink().map_err(|_| "invalid_recording")?;
    let clip =
        Zeroizing::new(validate_and_select_clean_10s(&read_wav(file)?, consent).map_err(qc_code)?);
    let (runtime, mut worker) = worker(runtime_dir, cancel).await?;
    let features = cancellable(
        cancel,
        extract_features_with_transport(
            worker.transport_mut(),
            runtime.root(),
            StepTier::default(),
            &clip,
        ),
    )
    .await;
    worker.terminate().await;
    let features = features?;
    if cancel.is_cancelled() {
        return Err("cancelled");
    }
    let store = ProfileStore::new(root.to_owned());
    let profile = store
        .save(
            &model_revision_hash(RuntimeCompatibility::MODEL_VERSION),
            features.feature_version,
            &features.bytes,
            &key,
        )
        .map_err(|_| "profile_failed")?;
    let id = profile.id.to_string();
    store
        .list()
        .map_err(|_| "profile_failed")?
        .into_iter()
        .find(|p| p.id == id)
        .map(Into::into)
        .ok_or("profile_failed")
}

fn sample_path(dir: Option<&Path>, id: &str) -> TaskResult<PathBuf> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("invalid_sample");
    }
    let root = match dir {
        Some(dir) => dir.to_owned(),
        None => std::env::current_exe()
            .map_err(|_| "invalid_sample")?
            .parent()
            .and_then(Path::parent)
            .ok_or("invalid_sample")?
            .join("Resources/voice-samples"),
    };
    let path = root.join(format!("{id}.wav"));
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("invalid_sample");
    }
    Ok(path)
}
fn write_preview(path: &Path, pcm: &[i16]) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.write(true).create_new(true).open(path)?;
    let size = (pcm.len() * 2) as u32;
    let mut bytes = Zeroizing::new(Vec::with_capacity(44 + size as usize));
    bytes.extend(b"RIFF");
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(PCM16_MONO_24K);
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    bytes.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
    if let Err(e) = file.write_all(&bytes) {
        let _ = fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}
pub async fn render_personal_voice_preview(
    task_id: &str,
    config: &FfiPersonalVoiceConfig,
    secret: &Zeroizing<String>,
    sample_id: &str,
    sample_dir: Option<&Path>,
    cancel: &Cancellation,
) -> TaskResult<(String, u32)> {
    let key = ProfileKey::from_base64(secret).map_err(|_| "invalid_key")?;
    let launch = personal_launch(config, key).map_err(|_| "invalid_config")?;
    let root = &launch.profile_store_root;
    let _lease = local_lease(root)?;
    let tasks = root.join("tasks");
    let path = managed_task_wav_path(&tasks, task_id)
        .map_err(|_| "invalid_config")?
        .with_file_name("preview.wav");
    let dir = tasks.join(task_id);
    if dir.try_exists().map_err(|_| "preview_failed")? {
        return Err("preview_failed");
    }
    let pcm =
        read_wav(File::open(sample_path(sample_dir, sample_id)?).map_err(|_| "invalid_sample")?)?;
    let (runtime, mut worker) = worker(launch.runtime_dir.as_deref(), cancel).await?;
    let source = VoiceSource::EncryptedProfile {
        profile_ref: launch.profile_ref,
        profile_key: launch.profile_key,
        profile_store_root: launch.profile_store_root,
    };
    let converted = cancellable(
        cancel,
        render_preview_with_transport(
            worker.transport_mut(),
            runtime.root(),
            launch.tier,
            source,
            &pcm,
        ),
    )
    .await;
    worker.terminate().await;
    let converted = converted?;
    if cancel.is_cancelled() {
        return Err("cancelled");
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if !tasks.exists() {
        builder.create(&tasks).map_err(|_| "preview_failed")?;
    }
    builder.create(&dir).map_err(|_| "preview_failed")?;
    let marker = dir.join(format!(".preview-{}", config.profile_id));
    if File::create_new(&marker)
        .and_then(|_| write_preview(&path, &converted))
        .is_err()
    {
        let _ = fs::remove_file(marker);
        let _ = fs::remove_dir(dir);
        return Err("preview_failed");
    }
    Ok((task_id.into(), (converted.len() / 24) as u32))
}
