//! Connection passwords in the OS keychain (macOS Keychain, Windows Credential Manager, Secret Service).
//! Secrets are never written to disk by us and never logged.

use crate::error::{AppError, AppResult};

const SERVICE: &str = "dev.socviewer.connection";

pub trait SecretStore: Send + Sync {
    fn get(&self, connection_id: &str) -> AppResult<Option<String>>;
    fn set(&self, connection_id: &str, secret: &str) -> AppResult<()>;
    fn delete(&self, connection_id: &str) -> AppResult<()>;
}

pub struct Keychain;

fn entry(connection_id: &str) -> AppResult<keyring::Entry> {
    keyring::Entry::new(SERVICE, connection_id).map_err(keychain_error)
}

// The keyring error text never contains the secret itself.
fn keychain_error(e: keyring::Error) -> AppError {
    AppError::Keychain(e.to_string())
}

impl SecretStore for Keychain {
    fn get(&self, connection_id: &str) -> AppResult<Option<String>> {
        match entry(connection_id)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keychain_error(e)),
        }
    }

    fn set(&self, connection_id: &str, secret: &str) -> AppResult<()> {
        entry(connection_id)?
            .set_password(secret)
            .map_err(keychain_error)
    }

    fn delete(&self, connection_id: &str) -> AppResult<()> {
        match entry(connection_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(keychain_error(e)),
        }
    }
}
