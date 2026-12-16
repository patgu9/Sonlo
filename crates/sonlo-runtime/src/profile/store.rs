use super::{
    envelope::MAX_ENVELOPE, open_profile_envelope, seal_profile_envelope, OpenedProfile,
    ProfileError, ProfileKey, SVP_FORMAT_VERSION,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ProfileId([u8; 16]);
impl ProfileId {
    pub fn generate() -> Result<Self, ProfileError> {
        let mut id = [0; 16];
        getrandom::getrandom(&mut id).map_err(|_| ProfileError::Random)?;
        Ok(Self(id))
    }
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}
impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}
impl FromStr for ProfileId {
    type Err = ProfileError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() != 32
            || !s
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(ProfileError::InvalidId);
        }
        let mut bytes = [0; 16];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16)
                .map_err(|_| ProfileError::InvalidId)?;
        }
        Ok(Self(bytes))
    }
}
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct ProfileRef {
    pub id: ProfileId,
    pub format_version: u16,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProfileSummary {
    pub id: String,
    pub format_version: u16,
    pub created_at_unix: u64,
}

pub(super) fn private_dir(root: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(root)?;
    if !root.symlink_metadata()?.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(unix)]
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    Ok(())
}
pub(super) fn private_file() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options.write(true);
    options
}
pub(super) fn exclusive(path: &Path) -> io::Result<File> {
    let file = private_file().create(true).truncate(false).open(path)?;
    FileExt::lock_exclusive(&file)?;
    Ok(file)
}
fn atomic_write(path: &Path, data: &[u8]) -> Result<(), ProfileError> {
    let tmp = path.with_extension(format!("{}.tmp", ProfileId::generate()?));
    let mut file = private_file().create_new(true).open(&tmp)?;
    let result = file
        .write_all(data)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    Ok(result?)
}

pub fn default_profile_store_root() -> Result<PathBuf, ProfileError> {
    let home = std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .ok_or(ProfileError::Missing)?;
    Ok(PathBuf::from(home).join("Library/Application Support/Sonlo/voice-profiles"))
}

pub struct ProfileStore {
    root: PathBuf,
}
impl ProfileStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
    pub fn list(&self) -> Result<Vec<ProfileSummary>, ProfileError> {
        let data = match fs::read(self.root.join("index.json")) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        let rows: Vec<ProfileSummary> = serde_json::from_slice(&data)?;
        for row in &rows {
            row.id.parse::<ProfileId>()?;
        }
        Ok(rows)
    }
    fn path(&self, id: ProfileId) -> PathBuf {
        self.root.join(format!("{id}.svp"))
    }
    fn write_index(&self, entries: &[ProfileSummary]) -> Result<(), ProfileError> {
        atomic_write(&self.root.join("index.json"), &serde_json::to_vec(entries)?)
    }
    pub fn save(
        &self,
        model_hash: &[u8; 32],
        feature_version: u16,
        features: &[u8],
        key: &ProfileKey,
    ) -> Result<ProfileRef, ProfileError> {
        let id = ProfileId::generate()?;
        let envelope = seal_profile_envelope(&id, model_hash, feature_version, features, key)?;
        private_dir(&self.root)?;
        let _lock = exclusive(&self.root.join(".index.lock"))?;
        let mut entries = self.list()?;
        let profile = ProfileRef {
            id,
            format_version: SVP_FORMAT_VERSION,
        };
        entries.push(ProfileSummary {
            id: id.to_string(),
            format_version: profile.format_version,
            created_at_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        });
        let path = self.path(id);
        atomic_write(&path, &envelope)?;
        if let Err(e) = self.write_index(&entries) {
            let _ = fs::remove_file(path);
            return Err(e);
        }
        Ok(profile)
    }
    pub fn load(
        &self,
        profile: &ProfileRef,
        expected_model_hash: &[u8; 32],
        key: &ProfileKey,
    ) -> Result<OpenedProfile, ProfileError> {
        if profile.format_version != SVP_FORMAT_VERSION {
            return Err(ProfileError::IncompatibleVersion);
        }
        let file = File::open(self.path(profile.id)).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                ProfileError::Missing
            } else {
                e.into()
            }
        })?;
        let mut data = Vec::new();
        file.take(MAX_ENVELOPE as u64 + 1).read_to_end(&mut data)?;
        open_profile_envelope(&data, &profile.id, expected_model_hash, key)
    }
    pub fn delete(&self, id: ProfileId) -> Result<(), ProfileError> {
        private_dir(&self.root)?;
        let _lock = exclusive(&self.root.join(".index.lock"))?;
        let mut entries = self.list()?;
        entries.retain(|row| row.id != id.to_string());
        if let Err(e) = fs::remove_file(self.path(id)) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(e.into());
            }
        }
        self.write_index(&entries)
    }
}

pub fn managed_task_wav_path(root: &Path, task_id: &str) -> Result<PathBuf, ProfileError> {
    if !(1..=64).contains(&task_id.len())
        || !task_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(ProfileError::InvalidId);
    }
    let dir = root.join(task_id);
    for path in [root, dir.as_path()] {
        match path.symlink_metadata() {
            Ok(meta) if !meta.is_dir() => return Err(ProfileError::InvalidId),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    let wav = dir.join("recording.wav");
    match wav.symlink_metadata() {
        Ok(meta) if !meta.is_file() => Err(ProfileError::InvalidId),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(wav),
    }
}

pub struct TempRecordingGuard {
    path: PathBuf,
    _lock: File,
}
impl TempRecordingGuard {
    pub fn new(root: &Path, task_id: &str) -> Result<Self, ProfileError> {
        let path = managed_task_wav_path(root, task_id)?;
        private_dir(root)?;
        let _tasks = exclusive(&root.join(".tasks.lock"))?;
        let dir = root.join(task_id);
        private_dir(&dir)?;
        let lock = private_file()
            .create(true)
            .truncate(false)
            .open(dir.join(".active"))?;
        FileExt::try_lock_exclusive(&lock)?;
        Ok(Self { path, _lock: lock })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn open_and_unlink(&mut self) -> Result<File, ProfileError> {
        if !self.path.symlink_metadata()?.is_file() {
            return Err(ProfileError::InvalidId);
        }
        let file = File::open(&self.path)?;
        fs::remove_file(&self.path)?;
        Ok(file)
    }
}
impl Drop for TempRecordingGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        if let Some(dir) = self.path.parent() {
            let _ = fs::remove_file(dir.join(".active"));
            let _ = fs::remove_dir(dir);
        }
    }
}
pub fn sweep_stale_tasks(root: &Path) -> Result<(), ProfileError> {
    private_dir(root)?;
    let _tasks = exclusive(&root.join(".tasks.lock"))?;
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Ok(path) = managed_task_wav_path(root, &name) else {
            continue;
        };
        let marker = entry.path().join(".active");
        let lock = private_file().create(true).truncate(false).open(&marker)?;
        match FileExt::try_lock_exclusive(&lock) {
            Ok(()) => {
                if path.try_exists()? {
                    fs::remove_file(path)?;
                }
                fs::remove_file(marker)?;
                fs::remove_dir(entry.path())?;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
