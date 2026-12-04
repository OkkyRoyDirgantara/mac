//! Vault key in the OS keystore (Windows Credential Manager / macOS Keychain) via `keyring`.

use mca_core::HostError;
use mca_core::host::SecretStore;
use zeroize::Zeroizing;

const SERVICE: &str = "MultiAccountClaude";
const USER: &str = "vault-key";

pub struct KeyringStore;

impl SecretStore for KeyringStore {
    fn vault_key(&self) -> Result<Zeroizing<[u8; 32]>, HostError> {
        let entry = keyring::Entry::new(SERVICE, USER)
            .map_err(|e| HostError::Os(format!("keystore: {e}")))?;
        match entry.get_secret() {
            Ok(bytes) if bytes.len() == 32 => {
                let bytes = Zeroizing::new(bytes);
                let mut key = Zeroizing::new([0u8; 32]);
                key.copy_from_slice(&bytes);
                Ok(key)
            }
            Ok(_) => Err(HostError::Os(
                "kunci vault di keystore berukuran salah".into(),
            )),
            Err(keyring::Error::NoEntry) => {
                let mut key = Zeroizing::new([0u8; 32]);
                getrandom::fill(key.as_mut()).map_err(|e| HostError::Os(format!("RNG: {e}")))?;
                entry
                    .set_secret(key.as_ref())
                    .map_err(|e| HostError::Os(format!("keystore: {e}")))?;
                Ok(key)
            }
            Err(e) => Err(HostError::Os(format!("keystore: {e}"))),
        }
    }
}
