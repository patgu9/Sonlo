use super::{
    profile_root, HelperCommand, NonZeroU64, Path, ProfileKey, Reply, ResponseLine, Zeroizing,
};
use serde::{Deserialize, Serialize};
use sonlo_ffi::voice_operations::profile_code;
use sonlo_runtime::profile::{CatalogRevision, NamedCatalog, NamedProfile, ProfileStore};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Cursor {
    revision: String,
    offset: usize,
}

#[derive(Serialize)]
pub(super) struct Page {
    revision: String,
    rows: Vec<Row>,
    next_cursor: Option<Cursor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    can_create_key: Option<bool>,
}

struct Row(NamedProfile);
impl Serialize for Row {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            #[serde(flatten)]
            summary: &'a sonlo_runtime::profile::ProfileSummary,
            display_name: &'a str,
        }
        Wire {
            summary: &self.0.summary,
            display_name: &self.0.display_name,
        }
        .serialize(serializer)
    }
}

fn revision(value: &str) -> Result<CatalogRevision, &'static str> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("invalid_config");
    }
    let mut bytes = [0; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&value[2 * i..2 * i + 2], 16).map_err(|_| "invalid_config")?;
    }
    Ok(CatalogRevision(bytes))
}

fn encoded_size(value: &impl Serialize) -> Result<usize, &'static str> {
    serde_json::to_vec(value)
        .map(|bytes| Zeroizing::new(bytes).len())
        .map_err(|_| "catalog_unreadable")
}

fn page(
    id: NonZeroU64,
    catalog: NamedCatalog,
    cursor: Option<Cursor>,
) -> Result<Reply, &'static str> {
    use std::fmt::Write;
    let mut rev = String::with_capacity(64);
    for b in catalog.revision.0 {
        write!(rev, "{b:02x}").map_err(|_| "catalog_unreadable")?;
    }
    let count = catalog.rows.len();
    let start = if let Some(c) = cursor {
        if c.revision != rev || c.offset == 0 || c.offset >= count {
            return Err("catalog_changed");
        }
        c.offset
    } else {
        0
    };
    let mut result = Page {
        revision: rev.clone(),
        rows: vec![],
        next_cursor: None,
        can_create_key: catalog.can_create_key.then_some(true),
    };
    let mut size = 0;
    for (index, row) in catalog.rows.into_iter().enumerate().skip(start) {
        let offset = index + 1;
        let row = Row(row);
        let cursor = (offset < count).then(|| Cursor {
            revision: rev.clone(),
            offset,
        });
        let frame = ResponseLine {
            id,
            reply: Reply::PersonalVoiceCatalog(Page {
                revision: rev.clone(),
                rows: vec![],
                next_cursor: cursor,
                can_create_key: None,
            }),
        };
        size += encoded_size(&row)? + usize::from(index > start);
        if encoded_size(&frame)? + size > 1_048_576 {
            if result.rows.is_empty() {
                return Err("catalog_unreadable");
            }
            break;
        }
        result.rows.push(row);
        if let Reply::PersonalVoiceCatalog(header) = frame.reply {
            result.next_cursor = header.next_cursor;
        }
    }
    Ok(Reply::PersonalVoiceCatalog(result))
}

fn store(dir: Option<&str>) -> Result<ProfileStore, &'static str> {
    profile_root(dir.map(Path::new))
        .map(ProfileStore::new)
        .map_err(|_| "catalog_unreadable")
}
fn key(secret: &Zeroizing<String>) -> Result<ProfileKey, &'static str> {
    ProfileKey::from_base64(secret).map_err(|e| profile_code(&e))
}
pub(super) fn handle(id: NonZeroU64, command: HelperCommand) -> Result<Reply, &'static str> {
    match command {
        HelperCommand::PersonalVoiceCatalog {
            profile_dir,
            profile_key,
            cursor,
        } => {
            let store = store(profile_dir.as_deref())?;
            let catalog = match profile_key {
                Some(secret) => store.catalog(&key(&secret)?),
                None => store.probe(),
            }
            .map_err(|e| profile_code(&e))?;
            page(id, catalog, cursor)
        }
        HelperCommand::PersonalVoiceRename {
            profile_dir,
            profile_id,
            profile_key,
            expected_revision,
            display_name,
        } => {
            store(profile_dir.as_deref())?
                .rename(
                    profile_id.parse().map_err(|_| "invalid_config")?,
                    revision(&expected_revision)?,
                    &display_name,
                    &key(&profile_key)?,
                )
                .map_err(|e| profile_code(&e))?;
            Ok(Reply::Ok {})
        }
        HelperCommand::PersonalVoiceDeleteNamed {
            profile_dir,
            profile_id,
            profile_key,
            expected_revision,
        } => {
            store(profile_dir.as_deref())?
                .delete_named(
                    profile_id.parse().map_err(|_| "invalid_config")?,
                    revision(&expected_revision)?,
                    &key(&profile_key)?,
                )
                .map_err(|e| profile_code(&e))?;
            Ok(Reply::Ok {})
        }
        _ => Err("invalid_command"),
    }
}
