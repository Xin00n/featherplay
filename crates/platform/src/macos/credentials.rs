//! The login keychain behind `keyring-core` (`apple-native-keyring-store`'s keychain store):
//! generic password items, one per entry, which the system unlocks at login.
//!
//! Items belong to the program that made them: another program reading one makes the system
//! ask the user first. An unsigned development build counts as a new program each time it's
//! rebuilt, so the system may ask again after a rebuild; a signed release keeps its items.
//!
//! The store is opened once, on first use, and the answer kept for the run: if it can't be,
//! [`store`] is an error that says so, every secret is refused, and the app keeps a sign-in
//! for this run only (in memory: nothing is ever written to a plain file). [`available`] is
//! that answer, and `supports(Feature::SecretStorage)` reads it.

use std::sync::{Arc, OnceLock};

use apple_native_keyring_store::keychain::Store;
use keyring_core::{CredentialStore, Error};

/// The modifiers every entry is made with: none (items go in the login keychain).
pub const MODIFIERS: &[(&str, &str)] = &[];

/// The most bytes one entry's secret holds. Windows' limit, so a value splits the same way
/// on every OS.
pub const MAX_SECRET_BYTES: usize = 2560;

/// The keychain store, opened on first use; or why it couldn't be.
fn opened() -> &'static Result<Arc<Store>, String> {
    static STORE: OnceLock<Result<Arc<Store>, String>> = OnceLock::new();
    STORE.get_or_init(|| {
        Store::new().map_err(|e| {
            let why = format!("the login keychain couldn't be opened: {e}");
            log::warn!("{why}");
            why
        })
    })
}

/// The OS's credential store, the login keychain, to make `keyring-core`'s default; an error
/// with the reason when it can't be opened.
pub fn store() -> Result<Arc<CredentialStore>, Error> {
    match opened() {
        Ok(store) => Ok(store.clone()),
        Err(why) => Err(Error::NoStorageAccess(why.clone().into())),
    }
}

/// The keychain store opened: secrets are kept across runs.
pub fn available() -> bool {
    opened().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    use keyring_core::Entry;

    /// A dummy entry through the real login keychain: stored, read back, deleted. The service
    /// and user are this test's own, so nothing of the app's is touched.
    /// `cargo nextest run -p featherplay-platform --lib --run-ignored only -E 'test(live_keychain)'`
    #[test]
    #[ignore = "writes a dummy item to the login keychain"]
    fn live_keychain_stores_reads_and_deletes_a_dummy_entry() {
        assert!(available(), "no keychain: {:?}", store().err());
        keyring_core::set_default_store(store().unwrap());
        let modifiers: HashMap<&str, &str> = MODIFIERS.iter().copied().collect();
        let entry = || Entry::new_with_modifiers("featherplay-test", "dummy", &modifiers).unwrap();
        let secret = "k=v; ".repeat(400) + "é";
        entry().set_secret(secret.as_bytes()).unwrap();
        assert_eq!(entry().get_secret().unwrap(), secret.as_bytes());
        entry().set_secret(b"short").unwrap();
        assert_eq!(entry().get_secret().unwrap(), b"short");
        entry().delete_credential().unwrap();
        assert!(matches!(entry().get_secret(), Err(Error::NoEntry)));
    }

    #[test]
    fn the_store_opens() {
        assert!(available(), "{:?}", store().err());
        assert!(crate::supports(crate::Feature::SecretStorage));
    }
}
