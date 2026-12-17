use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
};

pub const XVC_MANIFEST_SCHEMA_VERSION: u16 = 1;
pub const XVC_COREML_SCHEMA_VERSION: u16 = 2;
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoreMlModelPaths {
    pub acoustic: PathBuf,
    pub main: PathBuf,
    pub speaker: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CoreMlRuntimeManifest {
    schema_version: u16,
    protocol_version: u16,
    runtime_kind: String,
    model_id: String,
    model_version: String,
    feature_version: u16,
    models: CoreMlModelPaths,
    files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
struct ManifestSchemaHeader {
    schema_version: u16,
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
    fn check_coreml(m: &CoreMlRuntimeManifest) -> Result<(), SetupError> {
        if m.schema_version != XVC_COREML_SCHEMA_VERSION
            || m.protocol_version != XVC_PROTOCOL_VERSION
            || m.runtime_kind != "coreml"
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

impl SetupError {
    pub fn safe_code(&self) -> &'static str {
        match self {
            Self::Io(_) => "runtime_unavailable",
            Self::Manifest => "invalid_manifest",
            Self::Incompatible => "incompatible_runtime",
            Self::Path => "invalid_runtime_path",
            Self::Interpreter => "invalid_interpreter",
            Self::Size => "size_mismatch",
            Self::Checksum => "checksum_mismatch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifiedRuntimeKind {
    Python,
    CoreML,
}

enum VerifiedBackend {
    Python {
        interpreter: PathBuf,
        entrypoint: PathBuf,
    },
    CoreML {
        models: CoreMlModelPaths,
    },
}

pub struct VerifiedRuntime {
    root: PathBuf,
    backend: VerifiedBackend,
}

impl VerifiedRuntime {
    pub fn kind(&self) -> VerifiedRuntimeKind {
        match &self.backend {
            VerifiedBackend::Python { .. } => VerifiedRuntimeKind::Python,
            VerifiedBackend::CoreML { .. } => VerifiedRuntimeKind::CoreML,
        }
    }
    pub fn interpreter(&self) -> Option<&Path> {
        match &self.backend {
            VerifiedBackend::Python { interpreter, .. } => Some(interpreter),
            VerifiedBackend::CoreML { .. } => None,
        }
    }
    pub fn entrypoint(&self) -> Option<&Path> {
        match &self.backend {
            VerifiedBackend::Python { entrypoint, .. } => Some(entrypoint),
            VerifiedBackend::CoreML { .. } => None,
        }
    }
    pub fn coreml_models(&self) -> Option<&CoreMlModelPaths> {
        match &self.backend {
            VerifiedBackend::CoreML { models } => Some(models),
            VerifiedBackend::Python { .. } => None,
        }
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

fn validate_relative_components(root: &Path, name: &Path) -> Result<PathBuf, SetupError> {
    let mut path = root.to_owned();
    let mut count = 0usize;
    for part in name.components() {
        let Component::Normal(part) = part else {
            return Err(SetupError::Path);
        };
        count += 1;
        path.push(part);
        if path.symlink_metadata()?.is_symlink() {
            return Err(SetupError::Path);
        }
    }
    if count == 0 {
        return Err(SetupError::Path);
    }
    Ok(path)
}

fn regular(root: &Path, name: &Path) -> Result<File, SetupError> {
    let path = validate_relative_components(root, name)?;
    if !path.metadata()?.is_file() {
        return Err(SetupError::Path);
    }
    Ok(File::open(path)?)
}

fn verify_listed_files<'a>(
    root: &Path,
    files: &'a [ManifestFile],
) -> Result<HashSet<&'a Path>, SetupError> {
    let mut names = HashSet::new();
    let mut buffer = vec![0; 65536];
    for item in files {
        if !names.insert(item.path.as_path()) {
            return Err(SetupError::Path);
        }
        let mut file = match regular(root, &item.path) {
            Ok(file) => file,
            Err(SetupError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(SetupError::Path);
            }
            Err(err) => return Err(err),
        };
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
    Ok(names)
}

fn collect_tree_files(
    root: &Path,
    current: &Path,
    out: &mut Vec<PathBuf>,
) -> Result<(), SetupError> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_symlink() {
            return Err(SetupError::Path);
        }
        if meta.is_dir() {
            collect_tree_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path.strip_prefix(root).map_err(|_| SetupError::Path)?;
            out.push(rel.to_path_buf());
        } else {
            return Err(SetupError::Path);
        }
    }
    Ok(())
}

fn verify_coreml_model_dir(
    root: &Path,
    model_rel: &Path,
    listed: &HashSet<&Path>,
) -> Result<(), SetupError> {
    if model_rel.extension().and_then(|ext| ext.to_str()) != Some("mlmodelc") {
        return Err(SetupError::Path);
    }
    let dir = validate_relative_components(root, model_rel)?;
    if !dir.metadata()?.is_dir() {
        return Err(SetupError::Path);
    }
    let mut found = Vec::new();
    collect_tree_files(root, &dir, &mut found)?;
    if found.is_empty() {
        return Err(SetupError::Path);
    }
    for rel in &found {
        if !listed.contains(rel.as_path()) {
            return Err(SetupError::Path);
        }
    }
    Ok(())
}

fn strip_trailing_dots_and_slashes(dir: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for comp in dir.components() {
        if !matches!(comp, Component::CurDir) || normalized.as_os_str().is_empty() {
            normalized.push(comp);
        }
    }
    if normalized.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        normalized
    }
}

pub fn verify_runtime_dir(dir: &Path) -> Result<VerifiedRuntime, SetupError> {
    #[cfg(test)]
    super::RUNTIME_ACCESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if dir.as_os_str().is_empty() {
        return Err(SetupError::Path);
    }
    let normalized_root = strip_trailing_dots_and_slashes(dir);
    let root_meta = fs::symlink_metadata(&normalized_root)?;
    if root_meta.is_symlink() || !root_meta.is_dir() {
        return Err(SetupError::Path);
    }
    let root = fs::canonicalize(&normalized_root)?;
    let mut bytes = Vec::new();
    let manifest_file = match regular(&root, Path::new("manifest.json")) {
        Ok(file) => file,
        Err(SetupError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            if fs::read_dir(&root)?.next().is_some() {
                return Err(SetupError::Manifest);
            }
            return Err(SetupError::Io(err));
        }
        Err(err) => return Err(err),
    };
    manifest_file
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(SetupError::Manifest);
    }
    let header: ManifestSchemaHeader =
        serde_json::from_slice(&bytes).map_err(|_| SetupError::Manifest)?;
    match header.schema_version {
        XVC_MANIFEST_SCHEMA_VERSION => verify_python_manifest(root, &bytes),
        XVC_COREML_SCHEMA_VERSION => verify_coreml_manifest(root, &bytes),
        _ => Err(SetupError::Incompatible),
    }
}

fn verify_python_manifest(root: PathBuf, bytes: &[u8]) -> Result<VerifiedRuntime, SetupError> {
    let manifest: RuntimeManifest =
        serde_json::from_slice(bytes).map_err(|_| SetupError::Manifest)?;
    RuntimeCompatibility::check(&manifest)?;
    let names = verify_listed_files(&root, &manifest.files)?;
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
        backend: VerifiedBackend::Python {
            interpreter,
            entrypoint: root.join(manifest.entrypoint),
        },
        root,
    })
}

fn verify_coreml_manifest(root: PathBuf, bytes: &[u8]) -> Result<VerifiedRuntime, SetupError> {
    let manifest: CoreMlRuntimeManifest =
        serde_json::from_slice(bytes).map_err(|_| SetupError::Manifest)?;
    RuntimeCompatibility::check_coreml(&manifest)?;
    let names = verify_listed_files(&root, &manifest.files)?;
    let mut distinct_models = HashSet::new();
    for model_rel in [
        &manifest.models.acoustic,
        &manifest.models.main,
        &manifest.models.speaker,
    ] {
        if !distinct_models.insert(model_rel.as_path()) {
            return Err(SetupError::Path);
        }
        verify_coreml_model_dir(&root, model_rel, &names)?;
    }
    let mut all_files = Vec::new();
    collect_tree_files(&root, &root, &mut all_files)?;
    for rel in all_files {
        if rel == Path::new("manifest.json") {
            continue;
        }
        if !names.contains(rel.as_path()) {
            return Err(SetupError::Path);
        }
    }
    Ok(VerifiedRuntime {
        backend: VerifiedBackend::CoreML {
            models: manifest.models,
        },
        root,
    })
}
