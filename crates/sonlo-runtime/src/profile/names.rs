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
#[derive(Default)]
pub struct CommitGate;
impl CommitGate {
    pub fn cancel(&self) -> bool { false }
}
impl ProfileStore {
    pub fn catalog(&self, _: &ProfileKey) -> Result<NamedCatalog, ProfileError> { Err(ProfileError::Missing) }
    pub fn probe(&self) -> Result<NamedCatalog, ProfileError> { Err(ProfileError::Missing) }
    pub fn rename(&self, _: ProfileId, _: CatalogRevision, _: &str, _: &ProfileKey) -> Result<NamedProfile, ProfileError> { Err(ProfileError::Missing) }
    pub fn delete_named(&self, _: ProfileId, _: CatalogRevision, _: &ProfileKey) -> Result<(), ProfileError> { Err(ProfileError::Missing) }
    pub fn save_named(&self, _: &[u8;32], _: u16, _: &[u8], _: &ProfileKey, _: &CommitGate) -> Result<NamedProfile, ProfileError> { Err(ProfileError::Missing) }
}
