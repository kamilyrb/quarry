//! Connection passwords in the OS keychain (macOS Keychain, Windows Credential Manager, Secret Service).
//! Secrets are never written to disk by us and never logged.

use crate::error::{AppError, AppResult};

const SERVICE: &str = "dev.quarry.connection";

pub trait SecretStore: Send + Sync {
    fn get(&self, connection_id: &str) -> AppResult<Option<String>>;
    fn set(&self, connection_id: &str, secret: &str) -> AppResult<()>;
    fn delete(&self, connection_id: &str) -> AppResult<()>;
    /// Drops any in-memory copy, e.g. after the server rejected the password. No-op by default.
    fn forget(&self, _connection_id: &str) {}
}

/// The random key the app seals its keychain items with (ADR-0034), made on first use.
pub fn app_seal_key(secrets: &dyn SecretStore) -> AppResult<String> {
    use crate::domain::AI_GRANT_SECRET;
    if let Some(s) = secrets.get(AI_GRANT_SECRET)? {
        return Ok(s);
    }
    // Two v4 UUIDs: 244 random bits from the OS.
    let s = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    secrets.set(AI_GRANT_SECRET, &s)?;
    Ok(s)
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

/// Keeps passwords read from the keychain in memory for the life of the app, so macOS asks for keychain
/// access at most once per launch instead of on every connect (it ties "Always Allow" to the code
/// signature, which changes on every dev build). Nothing is written to disk. Failed reads are not
/// cached, so a denied prompt is asked again next time.
pub struct CachedSecrets<S> {
    inner: S,
    cache: std::sync::Mutex<Cache>,
}

#[derive(Default)]
struct Cache {
    values: std::collections::HashMap<String, Option<String>>,
    /// Bumped by every `set` / `delete` / `forget`. A read that started before one of those (e.g. while the
    /// macOS prompt was open) must not put its now-outdated value back.
    versions: std::collections::HashMap<String, u64>,
}

impl<S: SecretStore> CachedSecrets<S> {
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            cache: Default::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cache> {
        // The critical sections only insert/remove map entries; a poisoned lock leaves them consistent.
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records the outcome of a write: the new value if it succeeded, unknown (re-read) if it failed.
    fn after_write(&self, connection_id: &str, value: Option<Option<String>>) {
        let mut cache = self.lock();
        *cache.versions.entry(connection_id.to_string()).or_default() += 1;
        match value {
            Some(v) => cache.values.insert(connection_id.to_string(), v),
            None => cache.values.remove(connection_id),
        };
    }
}

impl<S: SecretStore> SecretStore for CachedSecrets<S> {
    fn get(&self, connection_id: &str) -> AppResult<Option<String>> {
        let version = {
            let cache = self.lock();
            if let Some(v) = cache.values.get(connection_id) {
                return Ok(v.clone());
            }
            cache.versions.get(connection_id).copied().unwrap_or(0)
        };
        let value = self.inner.get(connection_id)?;
        let mut cache = self.lock();
        if cache.versions.get(connection_id).copied().unwrap_or(0) == version {
            cache
                .values
                .insert(connection_id.to_string(), value.clone());
        }
        Ok(value)
    }

    fn set(&self, connection_id: &str, secret: &str) -> AppResult<()> {
        let result = self.inner.set(connection_id, secret);
        // On failure the keychain state is unknown: forget, so the next read asks the keychain.
        self.after_write(
            connection_id,
            result.is_ok().then(|| Some(secret.to_string())),
        );
        result
    }

    fn delete(&self, connection_id: &str) -> AppResult<()> {
        let result = self.inner.delete(connection_id);
        self.after_write(connection_id, result.is_ok().then_some(None));
        result
    }

    fn forget(&self, connection_id: &str) {
        self.after_write(connection_id, None);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Default)]
    struct Counting {
        map: Mutex<HashMap<String, String>>,
        reads: AtomicUsize,
        fail: Mutex<bool>,
    }

    impl SecretStore for Counting {
        fn get(&self, id: &str) -> AppResult<Option<String>> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if *self.fail.lock().unwrap() {
                return Err(AppError::Keychain("denied".into()));
            }
            Ok(self.map.lock().unwrap().get(id).cloned())
        }
        fn set(&self, id: &str, secret: &str) -> AppResult<()> {
            if *self.fail.lock().unwrap() {
                return Err(AppError::Keychain("denied".into()));
            }
            self.map.lock().unwrap().insert(id.into(), secret.into());
            Ok(())
        }
        fn delete(&self, id: &str) -> AppResult<()> {
            self.map.lock().unwrap().remove(id);
            Ok(())
        }
    }

    #[test]
    fn reads_the_keychain_once_per_connection() {
        let store = CachedSecrets::new(Counting::default());
        store
            .inner
            .map
            .lock()
            .unwrap()
            .insert("a".into(), "pw".into());
        for _ in 0..5 {
            assert_eq!(store.get("a").unwrap().as_deref(), Some("pw"));
        }
        assert_eq!(store.get("b").unwrap(), None);
        assert_eq!(store.get("b").unwrap(), None);
        assert_eq!(store.inner.reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn set_and_delete_keep_the_cache_in_step() {
        let store = CachedSecrets::new(Counting::default());
        store.set("a", "one").unwrap();
        assert_eq!(store.get("a").unwrap().as_deref(), Some("one"));
        store.set("a", "two").unwrap();
        assert_eq!(store.get("a").unwrap().as_deref(), Some("two"));
        store.delete("a").unwrap();
        assert_eq!(store.get("a").unwrap(), None);
        assert_eq!(
            store.inner.reads.load(Ordering::SeqCst),
            0,
            "all answered from the cache"
        );
    }

    #[test]
    fn a_read_overtaken_by_a_delete_does_not_restore_the_old_password() {
        use std::sync::mpsc;
        /// `get` returns the old password, but only after the test lets it (like an open macOS prompt).
        struct Slow {
            started: Mutex<mpsc::Sender<()>>,
            release: Mutex<mpsc::Receiver<()>>,
        }
        impl SecretStore for Slow {
            fn get(&self, _: &str) -> AppResult<Option<String>> {
                self.started.lock().unwrap().send(()).unwrap();
                self.release.lock().unwrap().recv().unwrap();
                Ok(Some("old-host-pw".into()))
            }
            fn set(&self, _: &str, _: &str) -> AppResult<()> {
                Ok(())
            }
            fn delete(&self, _: &str) -> AppResult<()> {
                Ok(())
            }
        }
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let store = std::sync::Arc::new(CachedSecrets::new(Slow {
            started: Mutex::new(started_tx),
            release: Mutex::new(release_rx),
        }));
        let reader = {
            let store = store.clone();
            std::thread::spawn(move || store.get("p").unwrap())
        };
        started_rx.recv().unwrap();
        store.delete("p").unwrap(); // the connection moved to a new host meanwhile
        release_tx.send(()).unwrap();
        assert_eq!(reader.join().unwrap().as_deref(), Some("old-host-pw"));
        // The late read must not have refilled the cache.
        assert_eq!(store.get("p").unwrap(), None);
    }

    #[test]
    fn forget_makes_the_next_read_ask_the_keychain() {
        let store = CachedSecrets::new(Counting::default());
        store
            .inner
            .map
            .lock()
            .unwrap()
            .insert("a".into(), "pw".into());
        store.get("a").unwrap();
        store.forget("a");
        store.get("a").unwrap();
        assert_eq!(store.inner.reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn denied_reads_and_failed_writes_are_not_cached() {
        let store = CachedSecrets::new(Counting::default());
        store
            .inner
            .map
            .lock()
            .unwrap()
            .insert("a".into(), "old".into());
        *store.inner.fail.lock().unwrap() = true;
        assert!(store.get("a").is_err());
        assert!(store.set("a", "new").is_err());
        *store.inner.fail.lock().unwrap() = false;
        // Asks the keychain again, and never returns the password that failed to save.
        assert_eq!(store.get("a").unwrap().as_deref(), Some("old"));
        assert_eq!(store.inner.reads.load(Ordering::SeqCst), 2);
    }
}
