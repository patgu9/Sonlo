use super::*;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

enum Action {
    Crash,
    Cancel(Arc<CommitGate>),
}
thread_local! {
    static FAULT:RefCell<Option<(&'static str,bool,Action)>>=const { RefCell::new(None) };
}
pub(super) fn checkpoint(path: &Path, after: bool) {
    FAULT.with_borrow_mut(|slot| {
        let Some((name, phase, _)) = slot else {
            return;
        };
        if *phase != after || !path.to_string_lossy().ends_with(*name) {
            return;
        }
        match slot.take().expect("armed").2 {
            Action::Crash => panic!("interrupted file replacement"),
            Action::Cancel(gate) => {
                gate.cancel();
            }
        }
    });
}
struct TempDirGuard(PathBuf);
impl TempDirGuard {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "sonlo-fault-{}",
            ProfileId::generate().expect("id")
        ));
        fs::create_dir(&path).expect("private test root");
        Self(path)
    }
    fn store(&self) -> ProfileStore {
        ProfileStore::new(self.0.clone())
    }
}
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// [TC-RT-211] Interrupt before and after actual replacements, then recover twice.
#[test]
fn catalog_file_interruptions_preserve_publication() {
    for (operation, files) in [
        (
            "create",
            &[".intent", ".svp", "names.svpn", "index.json"][..],
        ),
        ("delete", &[".intent", "index.json", "names.svpn"][..]),
        ("rename", &["names.svpn"][..]),
    ] {
        for &file in files {
            for after in [false, true] {
                let root = TempDirGuard::new();
                let store = root.store();
                let key = ProfileKey::from_bytes([1; 32]);
                let row = store
                    .save_named(&[1; 32], 1, b"x", &key, &CommitGate::default())
                    .expect("seed");
                let id = row.summary.id.parse().expect("id");
                let rev = store.catalog(&key).expect("catalog").revision;
                FAULT.set(Some((file, after, Action::Crash)));
                let result = std::panic::catch_unwind(|| match operation {
                    "create" => store
                        .save_named(&[1; 32], 1, b"y", &key, &CommitGate::default())
                        .map(drop),
                    "delete" => store.delete_named(id, rev, &key),
                    _ => store.rename(id, rev, "changed", &key).map(drop),
                });
                assert!(result.is_err() && FAULT.take().is_none());
                let expected = match operation {
                    "create" if file == "index.json" && after => 2,
                    "delete" if file == "names.svpn" || (file == "index.json" && after) => 0,
                    _ => 1,
                };
                for _ in 0..2 {
                    let page = root.store().catalog(&key).expect("recover");
                    assert_eq!(page.rows.len(), expected);
                    if operation == "rename" {
                        assert_eq!(
                            page.rows[0].display_name.as_str(),
                            if after { "changed" } else { "我的音色 1" }
                        );
                    }
                    assert_eq!(
                        fs::read_dir(&root.0)
                            .expect("files")
                            .flatten()
                            .filter(|e| e.path().extension().is_some_and(|v| v == "svp"))
                            .count(),
                        expected
                    );
                    assert!(!root.0.join(".intent").exists());
                    assert!(
                        !root.0.join(".profile-stage").exists(),
                        "{operation} {file} {after}"
                    );
                }
            }
        }
    }
}

/// [TC-RT-212] Cancellation on opposite sides of commit arbitration.
#[test]
fn catalog_cancel_race_obeys_commit_winner() {
    for (file, committed) in [("names.svpn", false), ("index.json", true)] {
        let root = TempDirGuard::new();
        let store = root.store();
        let key = ProfileKey::from_bytes([1; 32]);
        store
            .save_named(&[1; 32], 1, b"x", &key, &CommitGate::default())
            .expect("seed");
        let gate = Arc::new(CommitGate::default());
        FAULT.set(Some((file, false, Action::Cancel(gate.clone()))));
        let result = store.save_named(&[1; 32], 1, b"y", &key, &gate);
        assert!(FAULT.take().is_none());
        assert_eq!(result.is_ok(), committed);
        if !committed {
            assert!(matches!(result, Err(ProfileError::Cancelled)));
        }
        assert_eq!(
            root.store().catalog(&key).expect("recover").rows.len(),
            1 + usize::from(committed)
        );
    }
}

/// [TC-RT-213] Legacy authentication precedes marker repair after interruption.
#[test]
fn catalog_interrupted_migration_requires_original_key() {
    for file in ["names.svpn", "names.initialized"] {
        for after in [false, true] {
            let root = TempDirGuard::new();
            let key = ProfileKey::from_bytes([1; 32]);
            let store = root.store();
            let profile = store.save(&[7; 32], 1, b"legacy", &key).expect("legacy");
            FAULT.set(Some((file, after, Action::Crash)));
            assert!(std::panic::catch_unwind(|| store.catalog(&key)).is_err());
            assert!(FAULT.take().is_none());
            assert!(root
                .store()
                .catalog(&ProfileKey::from_bytes([2; 32]))
                .is_err());
            for _ in 0..2 {
                let page = root.store().catalog(&key).expect("recover");
                assert_eq!(page.rows[0].summary.id, profile.id.to_string());
                assert_eq!(page.rows[0].display_name.as_str(), "我的音色 1");
                assert_eq!(
                    fs::read(root.0.join("names.initialized")).expect("marker"),
                    b"SVN1"
                );
                assert!(!root.0.join(".profile-stage").exists());
            }
        }
    }
}

/// [TC-RT-217] Retry only a staged first index with no committed artifacts.
#[test]
fn catalog_first_index_interruption_allows_retry() {
    let root = TempDirGuard::new();
    let key = ProfileKey::from_bytes([1; 32]);
    let create = || {
        root.store()
            .save_named(&[1; 32], 1, b"x", &key, &CommitGate::default())
    };
    FAULT.set(Some(("index.json", false, Action::Crash)));
    assert!(std::panic::catch_unwind(create).is_err());
    assert!(FAULT.take().is_none());
    let stage = root.0.join(".profile-stage");
    assert_eq!(fs::read(&stage).expect("stage"), b"[]");
    assert!(
        !root
            .store()
            .probe()
            .expect("first index probe")
            .can_create_key
    );
    create().expect("retry");
    assert!(!stage.exists());
    fs::remove_file(root.0.join("index.json")).expect("remove index");
    fs::write(&stage, b"[]").expect("stage index");
    assert!(matches!(create(), Err(ProfileError::CatalogUnreadable)));
    assert_eq!(fs::read(stage).expect("preserved stage"), b"[]");
}
