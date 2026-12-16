use super::{
    store::{exclusive, private_dir, private_file},
    ProfileId,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, thiserror::Error)]
pub enum LeaseError {
    #[error("voice operation busy")]
    Busy,
    #[error("session or voice operation active")]
    BusyActiveSession,
    #[error("lease storage unavailable")]
    Io(#[from] io::Error),
}
#[derive(Serialize, Deserialize)]
struct Owner {
    pid: u32,
    profile_id: Option<String>,
}

fn confirmed_dead(pid: u32) -> bool {
    #[cfg(unix)]
    if pid > 0 && i32::try_from(pid).is_ok() {
        use std::process::{Command, Stdio};
        // EPERM also makes kill -0 fail. Only ESRCH permits recovery.
        return Command::new("/bin/kill")
            .env_clear()
            .env("LC_ALL", "C")
            .arg("-0")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .output()
            .is_ok_and(|result| {
                !result.status.success()
                    && String::from_utf8_lossy(&result.stderr)
                        .trim_end()
                        .ends_with("No such process")
            });
    }
    #[cfg(not(unix))]
    let _ = pid;
    false
}
fn live(path: &Path) -> io::Result<Option<Owner>> {
    super::store::regular(path)?;
    let bytes = match fs::read(path) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let owner: Owner = serde_json::from_slice(&bytes)?;
    if confirmed_dead(owner.pid) {
        fs::remove_file(path)?;
        Ok(None)
    } else {
        Ok(Some(owner))
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Session(Option<ProfileId>),
    Local,
    Delete(ProfileId),
}
pub struct OperationLease {
    path: PathBuf,
}
impl OperationLease {
    pub fn acquire_session(root: &Path, profile_id: Option<ProfileId>) -> Result<Self, LeaseError> {
        Self::acquire(root, Operation::Session(profile_id))
    }
    pub fn acquire_local_task(root: &Path) -> Result<Self, LeaseError> {
        Self::acquire(root, Operation::Local)
    }
    pub fn acquire_delete(root: &Path, profile_id: ProfileId) -> Result<Self, LeaseError> {
        Self::acquire(root, Operation::Delete(profile_id))
    }
    fn acquire(root: &Path, op: Operation) -> Result<Self, LeaseError> {
        private_dir(root)?;
        let _lock = exclusive(&root.join(".coordinator"))?;
        let session = root.join("session.lease");
        let task = root.join("local_task.lease");
        let deletion = |id| root.join(format!("delete-{id}.lease"));
        let (path, profile_id) = match op {
            Operation::Session(id) => {
                if live(&session)?.is_some() || live(&task)?.is_some() {
                    return Err(LeaseError::Busy);
                }
                if let Some(active) = id {
                    if live(&deletion(active))?.is_some() {
                        return Err(LeaseError::Busy);
                    }
                }
                (session, id)
            }
            Operation::Local => {
                if live(&session)?.is_some() || live(&task)?.is_some() {
                    return Err(LeaseError::BusyActiveSession);
                }
                for file in fs::read_dir(root)? {
                    let file = file?;
                    let name = file.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("delete-")
                        && name.ends_with(".lease")
                        && live(&file.path())?.is_some()
                    {
                        return Err(LeaseError::BusyActiveSession);
                    }
                }
                (task, None)
            }
            Operation::Delete(id) => {
                let path = deletion(id);
                if live(&task)?.is_some()
                    || live(&path)?.is_some()
                    || live(&session)?.is_some_and(|owner| owner.profile_id == Some(id.to_string()))
                {
                    return Err(LeaseError::BusyActiveSession);
                }
                (path, Some(id))
            }
        };
        let owner = Owner {
            pid: std::process::id(),
            profile_id: profile_id.map(|id| id.to_string()),
        };
        let mut file = private_file().create_new(true).open(&path)?;
        let lease = Self { path };
        file.write_all(&serde_json::to_vec(&owner).map_err(io::Error::other)?)?;
        Ok(lease)
    }
}
impl Drop for OperationLease {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
