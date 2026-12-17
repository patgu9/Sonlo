use super::{ProfileError, ProfileId};
use base64::{engine::general_purpose::STANDARD, Engine};
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305,
};
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroizing;

pub const SVP_MAGIC: [u8; 4] = *b"SVP1";
pub const SVP_FORMAT_VERSION: u16 = 1;
const HEADER: usize = 84;
const TAG: usize = 16;
pub(super) const MAX_ENVELOPE: usize = HEADER + 4 * 1024 * 1024 + TAG;

pub struct ProfileKey(Zeroizing<[u8; 32]>);
impl fmt::Debug for ProfileKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProfileKey(<redacted>)")
    }
}
impl ProfileKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }
    pub fn from_base64(secret: &Zeroizing<String>) -> Result<Self, ProfileError> {
        if secret.len() != 44 {
            return Err(ProfileError::InvalidKey);
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(33));
        STANDARD
            .decode_vec(secret.as_bytes(), &mut bytes)
            .map_err(|_| ProfileError::InvalidKey)?;
        let mut key = Self::from_bytes([0; 32]);
        if bytes.len() != 32 {
            return Err(ProfileError::InvalidKey);
        }
        key.0.copy_from_slice(&bytes);
        Ok(key)
    }
    pub(super) fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.0).into())
    }
}

pub fn model_revision_hash(revision: &str) -> [u8; 32] {
    Sha256::digest(revision.as_bytes()).into()
}

pub struct OpenedProfile {
    pub feature_version: u16,
    pub features: Zeroizing<Vec<u8>>,
}

pub fn seal_profile_envelope(
    id: &ProfileId,
    model_hash: &[u8; 32],
    feature_version: u16,
    features: &[u8],
    key: &ProfileKey,
) -> Result<Vec<u8>, ProfileError> {
    if feature_version != 1 {
        return Err(ProfileError::IncompatibleVersion);
    }
    if features.is_empty() || features.len() > MAX_ENVELOPE - HEADER - TAG {
        return Err(ProfileError::CorruptEnvelope);
    }
    let mut nonce = [0; 24];
    getrandom::getrandom(&mut nonce).map_err(|_| ProfileError::Random)?;
    let mut data = Vec::with_capacity(HEADER + features.len() + TAG);
    data.extend(SVP_MAGIC);
    data.extend(SVP_FORMAT_VERSION.to_le_bytes());
    data.extend(id.as_bytes());
    data.extend(model_hash);
    data.extend(feature_version.to_le_bytes());
    data.extend(nonce);
    data.extend((features.len() as u32).to_le_bytes());
    let sealed = key
        .cipher()
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: features,
                aad: &data,
            },
        )
        .map_err(|_| ProfileError::AuthenticationFailed)?;
    data.extend(sealed);
    Ok(data)
}

pub fn open_profile_envelope(
    bytes: &[u8],
    expected_id: &ProfileId,
    expected_model_hash: &[u8; 32],
    key: &ProfileKey,
) -> Result<OpenedProfile, ProfileError> {
    if bytes.len() <= HEADER + TAG || bytes.len() > MAX_ENVELOPE || bytes[..4] != SVP_MAGIC {
        return Err(ProfileError::CorruptEnvelope);
    }
    let len = u32::from_le_bytes(bytes[80..84].try_into().expect("fixed header"));
    if len as usize != bytes.len() - HEADER - TAG {
        return Err(ProfileError::CorruptEnvelope);
    }
    let feature_version = u16::from_le_bytes([bytes[54], bytes[55]]);
    if bytes[4..6] != SVP_FORMAT_VERSION.to_le_bytes()
        || &bytes[22..54] != expected_model_hash
        || feature_version != 1
    {
        return Err(ProfileError::IncompatibleVersion);
    }
    if &bytes[6..22] != expected_id.as_bytes() {
        return Err(ProfileError::AuthenticationFailed);
    }
    let features = key
        .cipher()
        .decrypt(
            bytes[56..80].into(),
            Payload {
                msg: &bytes[HEADER..],
                aad: &bytes[..HEADER],
            },
        )
        .map_err(|_| ProfileError::AuthenticationFailed)?;
    Ok(OpenedProfile {
        feature_version,
        features: Zeroizing::new(features),
    })
}
