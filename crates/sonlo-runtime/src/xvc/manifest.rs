use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
};

pub const XVC_MANIFEST_SCHEMA_VERSION: u16 = 1;
pub const XVC_PROTOCOL_VERSION: u16 = 1;
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    path: PathBuf,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeManifest {
    schema_version: u16,
    protocol_version: u16,
    model_id: String,
    model_version: String,
    feature_version: u16,
    interpreter: PathBuf,
    entrypoint: PathBuf,
    files: Vec<ManifestFile>,
}

pub struct RuntimeCompatibility;
impl RuntimeCompatibility {
    pub const MODEL_VERSION: &'static str = "v1";
    fn check(m: &RuntimeManifest) -> Result<(), SetupError> {
        if m.schema_version != XVC_MANIFEST_SCHEMA_VERSION
            || m.protocol_version != XVC_PROTOCOL_VERSION
            || m.model_id != "xvc"
            || m.model_version != Self::MODEL_VERSION
            || m.feature_version != 1
        {
            return Err(SetupError::Incompatible);
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("X-VC runtime unavailable")]
    Io(#[from] std::io::Error),
    #[error("invalid X-VC manifest")]
    Manifest,
    #[error("unsupported X-VC version")]
    Incompatible,
    #[error("invalid or unlisted runtime path")]
    Path,
    #[error("interpreter is not executable")]
    Interpreter,
    #[error("runtime file size mismatch")]
    Size,
    #[error("runtime checksum mismatch")]
    Checksum,
}

pub struct VerifiedRuntime {
    root: PathBuf,
    interpreter: PathBuf,
    entrypoint: PathBuf,
}
impl VerifiedRuntime {
    pub fn interpreter(&self) -> &Path {
        &self.interpreter
    }
    pub fn entrypoint(&self) -> &Path {
        &self.entrypoint
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
}

pub fn resolve_and_verify(dir: Option<&Path>) -> Result<VerifiedRuntime, SetupError> {
    if let Some(dir) = dir {
        return verify_runtime_dir(dir);
    }
    let home = std::env::var_os("HOME").ok_or(SetupError::Path)?;
    verify_runtime_dir(&PathBuf::from(home).join("Library/Application Support/Sonlo/xvc"))
}

fn regular(root: &Path, name: &Path) -> Result<File, SetupError> {
    let mut path = root.to_owned();
    for part in name.components() {
        let Component::Normal(part) = part else {
            return Err(SetupError::Path);
        };
        path.push(part);
        if path.symlink_metadata()?.is_symlink() {
            return Err(SetupError::Path);
        }
    }
    if !path.metadata()?.is_file() {
        return Err(SetupError::Path);
    }
    Ok(File::open(path)?)
}

pub fn verify_runtime_dir(dir: &Path) -> Result<VerifiedRuntime, SetupError> {
    #[cfg(test)]
    super::RUNTIME_ACCESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = fs::canonicalize(dir)?;
    let mut bytes = Vec::new();
    regular(&root, Path::new("manifest.json"))?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(SetupError::Manifest);
    }
    let manifest: RuntimeManifest =
        serde_json::from_slice(&bytes).map_err(|_| SetupError::Manifest)?;
    RuntimeCompatibility::check(&manifest)?;
    let mut names = HashSet::new();
    let mut buffer = vec![0; 65536];
    for item in &manifest.files {
        if !names.insert(item.path.as_path()) {
            return Err(SetupError::Path);
        }
        let mut file = regular(&root, &item.path)?;
        if file.metadata()?.len() != item.size {
            return Err(SetupError::Size);
        }
        let mut hash = Sha256::new();
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
        }
        if format!("{:x}", hash.finalize()) != item.sha256 {
            return Err(SetupError::Checksum);
        }
    }
    if !names.contains(manifest.interpreter.as_path())
        || !names.contains(manifest.entrypoint.as_path())
    {
        return Err(SetupError::Path);
    }
    for name in [
        "xvc_runtime.py",
        "bins/infer_utils.py",
        "configs/xvc.yaml",
        "ckpts/xvc.pt",
    ] {
        if root.join(name).try_exists()? && !names.contains(Path::new(name)) {
            return Err(SetupError::Path);
        }
    }
    let interpreter = root.join(manifest.interpreter);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if interpreter.metadata()?.permissions().mode() & 0o111 == 0 {
            return Err(SetupError::Interpreter);
        }
    }
    Ok(VerifiedRuntime {
        interpreter,
        entrypoint: root.join(manifest.entrypoint),
        root,
    })
}
