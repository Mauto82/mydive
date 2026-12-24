//! What the keychain holds: the providers' keys and the programs allowed to use the Mac.

use std::collections::HashMap;
use std::sync::Mutex;

use mydive_core::Notice;
use mydive_store::{KeyStore, Keychain, ProviderKind, allowed_clients, save_allowed_clients};

use crate::{CmdResult, err, notices, socket};

/// Work that touches the keychain, on a thread of its own. macOS may ask the user first (after an
/// update it does), and the call waits until they answer: on the main thread the orb, the tray and
/// the kill switch froze with it. One at a time, so two changes to a list are not mixed.
async fn off_main<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> CmdResult<T> {
    static ONE: Mutex<()> = Mutex::new(());
    tauri::async_runtime::spawn_blocking(move || {
        let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
        work()
    })
    .await
    .map_err(err)
}

/// Which providers have a key, never the keys themselves.
#[tauri::command]
pub async fn key_status() -> CmdResult<HashMap<String, bool>> {
    off_main(|| status(&Keychain)).await
}

fn status(keys: &dyn KeyStore) -> HashMap<String, bool> {
    [
        ProviderKind::Openrouter,
        ProviderKind::OpenaiCompat,
        ProviderKind::Anthropic,
        ProviderKind::Google,
    ]
    .into_iter()
    .filter_map(|k| k.key_account())
    .map(|a| {
        (
            a.to_string(),
            keys.get(a).ok().flatten().is_some_and(|k| !k.is_empty()),
        )
    })
    .collect()
}

#[tauri::command]
pub async fn set_api_key(provider: ProviderKind, key: String) -> CmdResult<()> {
    let account = provider
        .key_account()
        .ok_or_else(|| Notice::raw("this provider needs no key"))?;
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err(notices::KEY_EMPTY.plain());
    }
    off_main(move || Keychain.set(account, &key).map_err(err)).await?
}

#[tauri::command]
pub async fn delete_api_key(provider: ProviderKind) -> CmdResult<()> {
    let account = provider
        .key_account()
        .ok_or_else(|| Notice::raw("this provider needs no key"))?;
    off_main(move || Keychain.delete(account).map_err(err)).await?
}

/// The programs allowed to use the Mac through myDive: (name, path).
#[tauri::command]
pub async fn list_clients() -> CmdResult<Vec<(String, String)>> {
    off_main(|| socket::names(&allowed_clients(&Keychain))).await
}

/// Takes a program off the list: its next connection asks again.
#[tauri::command]
pub async fn forget_client(path: String) -> CmdResult<()> {
    off_main(move || forget(&Keychain, &path)).await?
}

fn forget(keys: &dyn KeyStore, path: &str) -> CmdResult<()> {
    let mut list = allowed_clients(keys);
    list.retain(|c| c != path);
    save_allowed_clients(keys, &list).map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Memory(Mutex<HashMap<String, String>>);

    impl KeyStore for Memory {
        fn get(&self, account: &str) -> anyhow::Result<Option<String>> {
            Ok(self.0.lock().unwrap().get(account).cloned())
        }
        fn set(&self, account: &str, secret: &str) -> anyhow::Result<()> {
            self.0.lock().unwrap().insert(account.into(), secret.into());
            Ok(())
        }
        fn delete(&self, account: &str) -> anyhow::Result<()> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    #[test]
    fn a_status_says_which_keys_there_are_and_not_what_they_are() {
        let keys = Memory::default();
        let google = ProviderKind::Google.key_account().unwrap();
        let router = ProviderKind::Openrouter.key_account().unwrap();
        keys.set(google, "secret").unwrap();
        keys.set(router, "").unwrap();
        let status = status(&keys);
        assert_eq!(status.len(), 4);
        assert!(status[google]);
        assert!(!status[router], "an empty key is no key");
    }

    #[test]
    fn a_forgotten_program_leaves_the_others() {
        let keys = Memory::default();
        let list = ["/a/Terminal.app".to_string(), "/a/Claude.app".to_string()];
        save_allowed_clients(&keys, &list).unwrap();
        forget(&keys, "/a/Terminal.app").unwrap();
        assert_eq!(allowed_clients(&keys), ["/a/Claude.app"]);
        forget(&keys, "/a/unknown").unwrap();
        assert_eq!(allowed_clients(&keys), ["/a/Claude.app"]);
        forget(&keys, "/a/Claude.app").unwrap();
        assert!(allowed_clients(&keys).is_empty());
    }
}
