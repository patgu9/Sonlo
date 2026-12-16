use super::{ProfileError, ProfileId, ProfileKey, ProfileStore, ProfileSummary};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogRevision(pub [u8; 32]);
pub struct NamedProfile {
    pub summary: ProfileSummary,
    pub display_name: Zeroizing<String>,
}
pub struct NamedCatalog {
    pub revision: CatalogRevision,
    pub rows: Vec<NamedProfile>,
    pub can_create_key: bool,
}
use super::{
    open_profile_envelope, seal_profile_envelope,
    store::{atomic_write, regular, sync_dir},
    LeaseError, OperationLease, SVP_FORMAT_VERSION,
};
use chacha20poly1305::aead::{Aead, Payload};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::Path,
    sync::atomic::{AtomicU8, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use ProfileError::CatalogUnreadable as Invalid;

const PENDING: u8 = 0;
const CANCELLED: u8 = 1;
const COMMITTING: u8 = 2;
const COMMITTED: u8 = 3;
const FAILED: u8 = 4;
#[derive(Default)]
pub struct CommitGate(AtomicU8);
impl CommitGate {
    fn claim(&self, state: u8) -> bool {
        self.0
            .compare_exchange(PENDING, state, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
    pub fn cancel(&self) -> bool {
        self.claim(CANCELLED)
    }
}

const NAMES: &str = "names.svpn";
const MARKER: &str = "names.initialized";
const INTENT: &str = ".intent";
const MAGIC: &[u8; 4] = b"SVN1";
const AAD: &[u8] = b"Sonlo/voice-profiles/namesSVN1";
type Names = BTreeMap<String, Zeroizing<String>>;

// Each authenticated entry has a fixed-width lowercase ID and a byte-counted UTF-8 value.
fn seal(names: &Names, key: &ProfileKey) -> Result<Vec<u8>, ProfileError> {
    let mut plain = Zeroizing::new(Vec::new());
    for (id, value) in names {
        plain.extend_from_slice(id.as_bytes());
        plain.extend_from_slice(&(value.len() as u64).to_le_bytes());
        plain.extend_from_slice(value.as_bytes());
    }
    let mut nonce = [0; 24];
    getrandom::getrandom(&mut nonce).map_err(|_| ProfileError::Random)?;
    let mut bytes = MAGIC.to_vec();
    bytes.extend(nonce);
    bytes.extend(
        key.cipher()
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: &plain,
                    aad: AAD,
                },
            )
            .map_err(|_| Invalid)?,
    );
    Ok(bytes)
}
fn open(bytes: &[u8], key: &ProfileKey) -> Result<Names, ProfileError> {
    if bytes.len() < 44 || !bytes.starts_with(MAGIC) {
        return Err(Invalid);
    }
    let plain = Zeroizing::new(
        key.cipher()
            .decrypt(
                bytes[4..28].into(),
                Payload {
                    msg: &bytes[28..],
                    aad: AAD,
                },
            )
            .map_err(|_| Invalid)?,
    );
    let mut rest = plain.as_slice();
    let mut names = Names::new();
    let mut seen = HashSet::new();
    while !rest.is_empty() {
        let header = rest.get(..40).ok_or(Invalid)?;
        let id = std::str::from_utf8(&header[..32]).map_err(|_| Invalid)?;
        id.parse::<ProfileId>().map_err(|_| Invalid)?;
        let len = usize::try_from(u64::from_le_bytes(
            header[32..].try_into().map_err(|_| Invalid)?,
        ))
        .map_err(|_| Invalid)?;
        rest = &rest[40..];
        let text = std::str::from_utf8(rest.get(..len).ok_or(Invalid)?).map_err(|_| Invalid)?;
        if text.is_empty()
            || text.trim() != text
            || !seen.insert(text)
            || names
                .last_key_value()
                .is_some_and(|(last, _)| last.as_str() >= id)
        {
            return Err(Invalid);
        }
        names.insert(id.into(), Zeroizing::new(text.into()));
        rest = &rest[len..];
    }
    Ok(names)
}
fn allocate(names: &Names) -> Zeroizing<String> {
    let mut n = 1;
    loop {
        let name = format!("我的音色 {n}");
        if !names.values().any(|v| **v == name) {
            return Zeroizing::new(name);
        }
        n += 1;
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Op {
    Create,
    Delete,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    op: Op,
    id: String,
}

struct State {
    rows: Vec<ProfileSummary>,
    names: Names,
    revision: CatalogRevision,
}
impl State {
    fn target(
        &self,
        id: ProfileId,
        expected: CatalogRevision,
    ) -> Result<ProfileSummary, ProfileError> {
        if self.revision != expected {
            return Err(ProfileError::CatalogChanged);
        }
        self.rows
            .iter()
            .find(|row| row.id == id.to_string())
            .cloned()
            .ok_or(ProfileError::Missing)
    }
}
fn remove(path: &Path) -> io::Result<()> {
    if regular(path)? {
        fs::remove_file(path)?;
    }
    Ok(())
}
fn only_recordings(tasks: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(tasks)? {
        let entry = entry?;
        if entry.file_name() == ".tasks.lock" && regular(&entry.path())? {
            continue;
        }
        if !entry.file_type()?.is_dir() {
            return Ok(false);
        }
        for artifact in fs::read_dir(entry.path())? {
            let artifact = artifact?;
            if !matches!(
                artifact.file_name().to_str(),
                Some("recording.wav" | ".active")
            ) || !regular(&artifact.path())?
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
fn remove_previews(tasks: &Path, id: &str) -> io::Result<()> {
    match tasks.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(m) if m.is_dir() => {}
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    for entry in fs::read_dir(tasks)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        let marker = dir.join(format!(".preview-{id}"));
        if regular(&marker)? {
            remove(&dir.join("preview.wav"))?;
            sync_dir(&dir)?;
            fs::remove_file(marker)?;
            sync_dir(&dir)?;
            let _ = fs::remove_dir(dir);
        }
    }
    sync_dir(tasks)
}

impl ProfileStore {
    fn revision(&self) -> Result<CatalogRevision, ProfileError> {
        let mut hash = Sha256::new();
        for file in ["index.json", NAMES] {
            let path = self.root.join(file);
            let data = if regular(&path)? {
                fs::read(path)?
            } else {
                vec![]
            };
            hash.update((data.len() as u64).to_le_bytes());
            hash.update(data);
        }
        Ok(CatalogRevision(hash.finalize().into()))
    }
    fn files(&self) -> Result<(bool, bool, bool), ProfileError> {
        let marker = self.root.join(MARKER);
        let initialized = regular(&marker)?;
        let has_ciphertext = regular(&self.root.join(NAMES))?;
        let pending = regular(&self.root.join(INTENT))?;
        if initialized && (!has_ciphertext || fs::read(marker)? != MAGIC) {
            return Err(Invalid);
        }
        if has_ciphertext {
            let file = self.root.join(NAMES);
            if fs::metadata(&file)?.len() < 44 || !fs::read(file)?.starts_with(MAGIC) {
                return Err(Invalid);
            }
        }
        Ok((initialized, has_ciphertext, pending))
    }
    pub(super) fn require_legacy(&self) -> Result<(), ProfileError> {
        if self.files()? != (false, false, false) {
            return Err(ProfileError::KeyRequired);
        }
        Ok(())
    }
    pub fn probe(&self) -> Result<NamedCatalog, ProfileError> {
        let _lock = self.lock()?;
        let rows = self.list_locked()?;
        let (initialized, has_ciphertext, pending) = self.files()?;
        if !rows.is_empty() || pending || has_ciphertext && !initialized {
            return Err(ProfileError::KeyRequired);
        }
        let mut fresh = !has_ciphertext;
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                if entry.file_name() == "leases" {
                    continue;
                }
                if entry.file_name() == "tasks" {
                    fresh = fresh && only_recordings(&entry.path())?;
                    continue;
                }
            }
            if entry.file_name() != ".index.lock" {
                fresh = false;
                if entry.path().extension().is_some_and(|ext| ext == "svp") {
                    return Err(Invalid);
                }
            }
        }
        Ok(NamedCatalog {
            revision: self.revision()?,
            rows: vec![],
            can_create_key: fresh,
        })
    }
    fn begin(&self, op: Op, id: ProfileId) -> Result<(), ProfileError> {
        atomic_write(
            &self.root.join(INTENT),
            &serde_json::to_vec(&Intent {
                op,
                id: id.to_string(),
            })?,
        )
    }
    fn finish(&self) -> Result<(), ProfileError> {
        remove(&self.root.join(".profile-stage"))?;
        remove(&self.root.join(INTENT))?;
        Ok(sync_dir(&self.root)?)
    }
    fn cleanup(&self, id: ProfileId) -> Result<(), ProfileError> {
        remove(&self.path(id))?;
        remove_previews(&self.root.join("tasks"), &id.to_string())?;
        Ok(sync_dir(&self.root)?)
    }
    pub(super) fn delete_legacy_locked(
        &self,
        id: ProfileId,
        rows: &[ProfileSummary],
    ) -> Result<(), ProfileError> {
        self.begin(Op::Delete, id)?;
        self.write_index(rows)?;
        self.cleanup(id)
            .and_then(|()| self.finish())
            .map_err(|_| ProfileError::CleanupPending)
    }
    pub(super) fn recover_if_needed(&self, key: &ProfileKey) -> Result<(), ProfileError> {
        if regular(&self.root.join(INTENT))? {
            self.state(key, false)?;
        }
        Ok(())
    }
    fn state(&self, key: &ProfileKey, creating: bool) -> Result<State, ProfileError> {
        let mut rows = self.list_locked()?;
        rows.sort_by(|a, b| (a.created_at_unix, &a.id).cmp(&(b.created_at_unix, &b.id)));
        let (initialized, has_ciphertext, pending) = self.files()?;
        let path = self.root.join(NAMES);
        let mut names = if has_ciphertext {
            open(&fs::read(&path)?, key)?
        } else {
            Names::new()
        };
        let ids: HashSet<_> = rows.iter().map(|r| r.id.as_str()).collect();
        for row in &rows {
            let id = row.id.parse()?;
            if !regular(&self.path(id))? {
                return Err(Invalid);
            }
            if !names.contains_key(&row.id) {
                let data = self.envelope(id)?;
                let hash = data
                    .get(22..54)
                    .ok_or(Invalid)?
                    .try_into()
                    .map_err(|_| Invalid)?;
                open_profile_envelope(&data, &id, hash, key)?;
            }
        }
        if !initialized && names.keys().any(|id| !ids.contains(id.as_str())) {
            return Err(Invalid);
        }
        let recovery = if pending {
            let intent: Intent = serde_json::from_slice(&fs::read(self.root.join(INTENT))?)?;
            let id = intent.id.parse::<ProfileId>()?;
            if !has_ciphertext && intent.op == Op::Create {
                return Err(Invalid);
            }
            (!ids.contains(intent.id.as_str())).then_some((intent.id, id))
        } else {
            None
        };
        // An omitted row can be a lost index entry. Only the pending ID permits cleanup.
        let allowed = recovery.as_ref().map(|(name, _)| name.as_str());
        for entry in fs::read_dir(&self.root)? {
            let file = entry?.file_name();
            if let Some(id) = file.to_string_lossy().strip_suffix(".svp") {
                if !ids.contains(id) && allowed != Some(id) {
                    return Err(Invalid);
                }
            }
        }
        let mut changed = false;
        if let Some((name, id)) = recovery {
            self.cleanup(id).map_err(|_| ProfileError::CleanupPending)?;
            changed = names.remove(&name).is_some();
        }
        let old_len = names.len();
        names.retain(|id, _| ids.contains(id.as_str()));
        changed |= old_len != names.len();
        for row in &rows {
            if !names.contains_key(&row.id) {
                names.insert(row.id.clone(), allocate(&names));
                changed = true;
            }
        }
        if creating && !regular(&self.root.join("index.json"))? {
            self.write_index(&[])?;
        }
        if changed || creating && !has_ciphertext {
            atomic_write(&path, &seal(&names, key)?)?;
        }
        if !initialized && (has_ciphertext || creating || changed) {
            atomic_write(&self.root.join(MARKER), MAGIC)?;
        }
        if pending || regular(&self.root.join(".profile-stage"))? {
            self.finish().map_err(|_| ProfileError::CleanupPending)?;
        }
        Ok(State {
            rows,
            names,
            revision: self.revision()?,
        })
    }
    pub fn catalog(&self, key: &ProfileKey) -> Result<NamedCatalog, ProfileError> {
        let _lock = self.lock()?;
        let State {
            rows,
            mut names,
            revision,
        } = self.state(key, false)?;
        let rows = rows
            .into_iter()
            .map(|summary| {
                Ok(NamedProfile {
                    display_name: names.remove(&summary.id).ok_or(Invalid)?,
                    summary,
                })
            })
            .collect::<Result<_, ProfileError>>()?;
        Ok(NamedCatalog {
            rows,
            revision,
            can_create_key: false,
        })
    }
    pub fn rename(
        &self,
        id: ProfileId,
        expected: CatalogRevision,
        input: &str,
        key: &ProfileKey,
    ) -> Result<NamedProfile, ProfileError> {
        let _lock = self.lock()?;
        let mut state = self.state(key, false)?;
        let summary = state.target(id, expected)?;
        let text = input.trim();
        if text.is_empty() {
            return Err(ProfileError::NameEmpty);
        }
        let display_name = Zeroizing::new(text.to_owned());
        if state.names[&summary.id].as_str() != text {
            if state.names.values().any(|v| v.as_str() == text) {
                return Err(ProfileError::NameDuplicate);
            }
            state.names.insert(summary.id.clone(), display_name.clone());
            atomic_write(&self.root.join(NAMES), &seal(&state.names, key)?)?;
        }
        Ok(NamedProfile {
            summary,
            display_name,
        })
    }
    pub(super) fn delete_lease(&self, id: ProfileId) -> Result<OperationLease, ProfileError> {
        super::store::private_dir(&self.root)?;

        OperationLease::acquire_delete(&self.root.join("leases"), id).map_err(|e| match e {
            LeaseError::Io(e) => ProfileError::Io(e),
            _ => ProfileError::SessionActive,
        })
    }
    pub fn delete_named(
        &self,
        id: ProfileId,
        expected: CatalogRevision,
        key: &ProfileKey,
    ) -> Result<(), ProfileError> {
        let _lease = self.delete_lease(id)?;
        let _lock = self.lock()?;
        let mut state = self.state(key, false)?;
        let target = state.target(id, expected)?;
        state.rows.retain(|r| r.id != target.id);
        state.names.remove(&target.id);
        let data = seal(&state.names, key)?;
        self.begin(Op::Delete, id)?;
        if let Err(e) = self.write_index(&state.rows) {
            if self.list_locked()?.iter().any(|r| r.id == target.id) {
                self.finish()?;
                return Err(e);
            }
            return Err(ProfileError::CleanupPending);
        }
        self.cleanup(id)
            .and_then(|()| atomic_write(&self.root.join(NAMES), &data))
            .and_then(|()| self.finish())
            .map_err(|_| ProfileError::CleanupPending)
    }
    pub fn save_named(
        &self,
        hash: &[u8; 32],
        version: u16,
        features: &[u8],
        key: &ProfileKey,
        gate: &CommitGate,
    ) -> Result<NamedProfile, ProfileError> {
        let result = self.publish(hash, version, features, key, gate);
        let state = if result.is_ok() { COMMITTED } else { FAILED };
        let _ = gate
            .0
            .compare_exchange(COMMITTING, state, Ordering::AcqRel, Ordering::Acquire);
        gate.claim(FAILED);
        result
    }
    fn publish(
        &self,
        hash: &[u8; 32],
        version: u16,
        features: &[u8],
        key: &ProfileKey,
        gate: &CommitGate,
    ) -> Result<NamedProfile, ProfileError> {
        if gate.0.load(Ordering::Acquire) != PENDING {
            return Err(ProfileError::Cancelled);
        }
        let id = ProfileId::generate()?;
        let envelope = seal_profile_envelope(&id, hash, version, features, key)?;
        let _lock = self.lock()?;
        let mut state = self.state(key, true)?;
        let summary = ProfileSummary {
            id: id.to_string(),
            format_version: SVP_FORMAT_VERSION,
            created_at_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        };
        let display_name = allocate(&state.names);
        state.names.insert(summary.id.clone(), display_name.clone());
        state.rows.push(summary.clone());
        let data = seal(&state.names, key)?;
        self.begin(Op::Create, id)?;
        let result = (|| {
            atomic_write(&self.path(id), &envelope)?;
            atomic_write(&self.root.join(NAMES), &data)?;
            if !gate.claim(COMMITTING) {
                return Err(ProfileError::Cancelled);
            }
            self.write_index(&state.rows)
        })();
        if let Err(e) = result {
            if !self.list_locked()?.iter().any(|r| r.id == summary.id) {
                self.state(key, false)?;
                return Err(e);
            }
        }
        self.finish()?;
        Ok(NamedProfile {
            summary,
            display_name,
        })
    }
}
