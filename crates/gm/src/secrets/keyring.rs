//! Where the store's key is on Linux: in the Secret Service (GNOME Keyring, KWallet, KeePassXC)
//! when one is running, else in a file only the user may read.
//!
//! A machine can have the service today and not tomorrow (a login over SSH), so the choice is
//! written down once made. Without that, a key that can't be reached would be replaced with a new
//! one, and nothing stored would open.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};

use super::store::{key_file, new_key, parse_key};

type Key = [u8; 32];

/// What keeps one password for gm.
pub(super) trait Service {
    fn get(&self) -> Result<Option<String>>;
    fn set(&self, key: &str) -> Result<()>;
}

/// The note, next to the key file, that says where the key is.
fn note(file: &Path) -> PathBuf {
    file.with_file_name("keystore")
}

/// "secret-service" once the key is in one, else "file".
pub(super) fn chosen(file: &Path) -> &'static str {
    match std::fs::read_to_string(note(file)) {
        Ok(t) if t.trim() == "secret-service" => "secret-service",
        _ => "file",
    }
}

/// The key, and the choice of where it stays. `running` is the service when one runs.
pub(super) fn key(file: &Path, running: impl FnOnce() -> Option<Result<Box<dyn Service>>>) -> Result<Key> {
    let settled = std::fs::read_to_string(note(file)).unwrap_or_default();
    match settled.trim() {
        "secret-service" => {
            let found = match running() {
                None => Err(anyhow!("none is running")),
                Some(s) => s.and_then(|s| s.get()),
            };
            match found {
                Ok(Some(k)) => {
                    let k = parse_key(&k).ok_or_else(|| anyhow!("the Secret Service's gittem key is malformed"))?;
                    // Left over from a move that was cut short.
                    if key_file(file)?.is_some_and(|f| f == k) {
                        std::fs::remove_file(file)?;
                    }
                    Ok(k)
                }
                Ok(None) => bail!("the Secret Service no longer has gittem's key: {AGAIN}"),
                Err(e) => bail!(
                    "gittem's key is in the Secret Service, which can't be reached ({e:#}): log in to the desktop and unlock it. Or {AGAIN}"
                ),
            }
        }
        "file" => key_file(file)?.map_or_else(|| new_key(file), Ok),
        _ => {
            let there = key_file(file)?;
            let Some(service) = running() else { return there.map_or_else(|| new_key(file), Ok) };
            match service.and_then(|s| settle(s.as_ref(), there)) {
                Ok(k) => {
                    crate::files::write_private(&note(file), b"secret-service\n")?;
                    if there.is_some() {
                        std::fs::remove_file(file)?;
                    }
                    Ok(k)
                }
                // It is locked, nobody answered, or it has another store's key. Not asked again.
                Err(e) => {
                    eprintln!("gm: keeping the secrets store's key in {}: {e:#}", file.display());
                    crate::files::write_private(&note(file), b"file\n")?;
                    there.map_or_else(|| new_key(file), Ok)
                }
            }
        }
    }
}

const AGAIN: &str = "remove the file `keystore` in gm's secrets folder and sync again: gm secrets sync";

/// Put the key in the service (a new one when there is none yet) and read it back.
fn settle(service: &dyn Service, there: Option<Key>) -> Result<Key> {
    let has = service.get()?.map(|k| parse_key(&k).ok_or_else(|| anyhow!("the key it has is malformed")));
    let has = has.transpose()?;
    match (has, there) {
        (Some(k), None) => return Ok(k),
        (Some(k), Some(t)) if k == t => return Ok(k),
        (Some(_), Some(_)) => bail!("the Secret Service has the key of another store"),
        (None, _) => {}
    }
    let mut k = there.unwrap_or_default();
    if there.is_none() {
        getrandom::fill(&mut k).map_err(|e| anyhow!("{e}"))?;
    }
    service.set(&crate::text::hex(&k))?;
    // What counts is what it gives back: another gm may have been first, or it may keep nothing.
    match service.get()?.and_then(|v| parse_key(&v)) {
        Some(back) if there.is_none() || there == Some(back) => Ok(back),
        _ => bail!("the Secret Service didn't keep the key"),
    }
}

/// The desktop's Secret Service, over D-Bus.
#[cfg(target_os = "linux")]
pub(super) mod desktop {
    use std::sync::Arc;
    use std::time::Duration;

    use anyhow::{Result, anyhow};

    use super::Service;

    struct Desktop;

    /// The service when one is running. One that is only installed isn't started: on a server
    /// that would ask for a password nobody can type.
    pub fn running() -> Option<Result<Box<dyn Service>>> {
        let owned = apart(|| {
            let bus = zbus::blocking::Connection::session()?;
            let names = zbus::blocking::fdo::DBusProxy::new(&bus)?;
            Ok(names.name_has_owner("org.freedesktop.secrets".try_into()?)?)
        });
        // No bus is no desktop.
        owned.unwrap_or(false).then(|| Ok(Box::new(Desktop) as Box<dyn Service>))
    }

    /// On a thread of its own, since D-Bus here waits and may be called from async code, and with
    /// an end: a locked keyring asks the user, who may not be there.
    fn apart<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(f()));
        rx.recv_timeout(Duration::from_secs(60)).map_err(|_| anyhow!("it didn't answer; is it locked?"))?
    }

    fn entry() -> Result<keyring_core::Entry> {
        let store: Arc<keyring_core::CredentialStore> = zbus_secret_service_keyring_store::Store::new()?;
        Ok(keyring_core::Entry::new_in_store(&store, "gittem-secrets", "store-key")?)
    }

    impl Service for Desktop {
        fn get(&self) -> Result<Option<String>> {
            apart(|| match entry()?.get_password() {
                Ok(k) => Ok(Some(k)),
                Err(keyring_core::Error::NoEntry) => Ok(None),
                Err(e) => Err(e.into()),
            })
        }

        fn set(&self, key: &str) -> Result<()> {
            let key = key.to_string();
            apart(move || Ok(entry()?.set_password(&key)?))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[derive(Clone, Default)]
    struct Fake {
        has: Rc<RefCell<Option<String>>>,
        broken: bool,
    }

    impl Service for Fake {
        fn get(&self) -> Result<Option<String>> {
            if self.broken {
                bail!("locked");
            }
            Ok(self.has.borrow().clone())
        }
        fn set(&self, key: &str) -> Result<()> {
            *self.has.borrow_mut() = Some(key.into());
            Ok(())
        }
    }

    fn file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gm-keyring-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("store.key")
    }

    fn with(f: &Path, s: &Fake) -> Result<Key> {
        let s = s.clone();
        key(f, move || Some(Ok(Box::new(s) as Box<dyn Service>)))
    }

    #[test]
    fn without_a_service_the_key_is_a_file() {
        let f = file("none");
        let k = key(&f, || None).unwrap();
        assert_eq!((key(&f, || None).unwrap(), key_file(&f).unwrap()), (k, Some(k)));
        assert_eq!(chosen(&f), "file");
        // A desktop later: the key moves, and stores sealed with it still open.
        let s = Fake::default();
        assert_eq!(with(&f, &s).unwrap(), k);
        assert_eq!((chosen(&f), f.exists()), ("secret-service", false));
        assert_eq!(with(&f, &s).unwrap(), k);
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_service_that_is_gone_is_said_and_no_new_key_is_made() {
        let f = file("gone");
        let s = Fake::default();
        let k = with(&f, &s).unwrap();
        assert!(!f.exists(), "a new key goes straight to the service");
        for e in [key(&f, || None), with(&f, &Fake { broken: true, ..s.clone() }), with(&f, &Fake::default())] {
            assert!(e.unwrap_err().to_string().contains("gm secrets sync"));
        }
        assert!(!f.exists());
        assert_eq!(with(&f, &s).unwrap(), k);
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_locked_service_or_another_stores_key_keeps_the_file() {
        for (name, s) in [
            ("locked", Fake { broken: true, ..Fake::default() }),
            ("other", Fake { has: Rc::new(RefCell::new(Some("07".repeat(32)))), broken: false }),
        ] {
            let f = file(name);
            let k = key(&f, || None).unwrap();
            assert_eq!(with(&f, &s).unwrap(), k);
            assert_eq!(chosen(&f), "file");
            // Decided: the service isn't asked at every command.
            assert_eq!(key(&f, || panic!("asked again")).unwrap(), k);
            std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
        }
    }
}
