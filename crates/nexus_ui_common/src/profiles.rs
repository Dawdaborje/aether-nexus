//! The profiles this app knows: each is one account on one server. The list and the active one are in `profiles.json`,
//! which holds no secret; the sign-ins are in the secret store under the same ids (`nexus_auth::Vault`).

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use nexus_auth::{new_profile_id, Vault};
use nexus_platform::SecretStore;
use serde::{Deserialize, Serialize};

const NAME_MAX: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub address: String,
    pub server_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profiles {
    pub active: Option<String>,
    pub list: Vec<Profile>,
}

/// `server.json`, which the app wrote before it had profiles.
#[derive(Deserialize)]
struct Before {
    address: String,
    server_id: String,
}

pub fn same_address(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.trim().trim_end_matches('/').to_ascii_lowercase();
    plain(a) == plain(b)
}

fn host(address: &str) -> &str {
    let rest = address.trim().split_once("://").map_or(address.trim(), |(_, rest)| rest);
    rest.split('/').next().unwrap_or(rest)
}

impl Profiles {
    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.list.iter().find(|p| p.id == id)
    }

    /// The profile to open at start.
    pub fn first(&self) -> Option<&Profile> {
        self.active.as_deref().and_then(|id| self.get(id)).or(self.list.first())
    }

    /// Keep a profile that has just signed in. One already known keeps its name; a new one is named `label`, or its server's
    /// host, with a number when the name is taken.
    pub fn signed_in(&mut self, id: &str, address: &str, server_id: &str, label: Option<&str>) {
        if let Some(known) = self.list.iter_mut().find(|p| p.id == id) {
            (known.address, known.server_id) = (address.into(), server_id.into());
            return;
        }
        let base = label.unwrap_or(host(address)).to_string();
        let name = std::iter::once(base.clone())
            .chain((2..).map(|n| format!("{base} ({n})")))
            .find(|name| self.list.iter().all(|p| p.name != *name))
            .expect("the numbers do not run out");
        self.list.push(Profile { id: id.into(), name, address: address.into(), server_id: server_id.into() });
    }

    pub fn rename(&mut self, id: &str, name: &str) {
        let name: String = name.trim().chars().take(NAME_MAX).collect();
        if let (false, Some(p)) = (name.is_empty(), self.list.iter_mut().find(|p| p.id == id)) {
            p.name = name;
        }
    }

    /// Give a profile its organization's name, unless the person has named it themselves.
    pub fn name_after(&mut self, id: &str, label: Option<&str>, organization: &str) {
        let given = |p: &Profile| [Some(host(&p.address)), label].into_iter().flatten().any(|base| {
            p.name.strip_prefix(base).is_some_and(|rest| rest.is_empty() || rest.starts_with(" ("))
        });
        if self.get(id).is_some_and(given) {
            self.rename(id, organization);
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.list.retain(|p| p.id != id);
        if self.active.as_deref() == Some(id) {
            self.active = None;
        }
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let write = || {
            let tmp = dir.join("profiles.json.tmp");
            std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
            std::fs::rename(tmp, dir.join("profiles.json"))
        };
        write().map_err(|e| format!("could not save the profiles: {e}"))
    }
}

/// The saved profiles, and what to tell the person if something went wrong. A sign-in from before profiles becomes one:
/// `server.json` goes last, so an interrupted move is finished at the next start.
pub fn load(dir: &Path, store: Arc<dyn SecretStore>) -> (Profiles, Option<String>) {
    let file = dir.join("profiles.json");
    let mut profiles = match std::fs::read(&file) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(profiles) => profiles,
            Err(e) => {
                // Set aside, never overwritten: it names the places of sign-ins in the secret store.
                let _ = std::fs::rename(&file, dir.join("profiles.broken.json"));
                return (Profiles::default(), Some(format!("the saved profiles could not be read: {e}")));
            }
        },
        Err(e) if e.kind() == ErrorKind::NotFound => Profiles::default(),
        Err(e) => return (Profiles::default(), Some(format!("the saved profiles could not be read: {e}"))),
    };
    let error = move_old(dir, store, &mut profiles).err();
    (profiles, error)
}

fn move_old(dir: &Path, store: Arc<dyn SecretStore>, profiles: &mut Profiles) -> Result<(), String> {
    let file = dir.join("server.json");
    let Some(old) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Before>(&b).ok()) else {
        return Ok(());
    };
    let known = profiles.list.iter().find(|p| p.server_id == old.server_id && same_address(&p.address, &old.address));
    let id = match known {
        Some(p) => p.id.clone(),
        None => {
            let id = new_profile_id();
            profiles.signed_in(&id, &old.address, &old.server_id, None);
            profiles.active.get_or_insert(id.clone());
            profiles.save(dir)?;
            id
        }
    };
    Vault::new(store, &old.server_id, &id)
        .and_then(|vault| vault.adopt_unprofiled(&old.server_id))
        .map_err(|e| format!("could not move the saved sign-in: {e}"))?;
    log::info!("the saved sign-in is now a profile");
    std::fs::remove_file(file).map_err(|e| format!("could not remove the old settings: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_testkit::MemorySecrets;

    struct Dir(std::path::PathBuf);
    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("nx-profiles-{}", new_profile_id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_profile_takes_its_organizations_name_unless_it_was_given_one() {
        let mut p = Profiles::default();
        for (id, label) in [("a", None), ("b", None), ("c", Some("Aether")), ("d", None)] {
            p.signed_in(id, "https://a.example/x", "srv", label);
        }
        p.rename("d", "Mine");
        for id in ["a", "b", "c", "d"] {
            p.name_after(id, Some("Aether"), "Acme");
        }
        assert_eq!(p.list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Acme", "Acme", "Acme", "Mine"]);
    }

    #[test]
    fn an_old_server_json_becomes_a_profile_that_is_still_signed_in() {
        let (dir, store) = (Dir::new(), Arc::new(MemorySecrets::default()));
        let old = br#"{"address":"https://a.example","server_id":"srv"}"#;
        std::fs::write(dir.0.join("server.json"), old).unwrap();
        for (name, value) in [("device_key", &[7u8; 32][..]), ("device_id", b"d"), ("refresh", b"token")] {
            store.set(&format!("nexus/srv/{name}"), value).unwrap();
        }
        let (profiles, error) = load(&dir.0, store.clone());
        assert_eq!(error, None);
        let p = profiles.first().unwrap();
        assert_eq!((p.name.as_str(), p.server_id.as_str()), ("a.example", "srv"));
        let vault = Vault::new(store.clone(), "srv", &p.id).unwrap();
        assert_eq!(vault.refresh_token().unwrap().as_deref(), Some("token"));
        assert_eq!(store.keys().len(), 3, "the old copy is gone");
        assert!(!dir.0.join("server.json").exists());
        assert_eq!(load(&dir.0, store.clone()), (profiles.clone(), None), "the next start finds the same");
        // The move was interrupted after the list was saved: it is finished, not repeated.
        std::fs::write(dir.0.join("server.json"), old).unwrap();
        assert_eq!(load(&dir.0, store), (profiles, None));
    }

    #[test]
    fn a_damaged_list_is_set_aside_and_said() {
        let dir = Dir::new();
        std::fs::write(dir.0.join("profiles.json"), "{").unwrap();
        let (profiles, error) = load(&dir.0, Arc::new(MemorySecrets::default()));
        assert!(profiles.list.is_empty() && error.is_some());
        assert!(dir.0.join("profiles.broken.json").exists());
    }

    #[test]
    fn names_are_told_apart_and_a_removed_profile_takes_nothing_with_it() {
        let mut p = Profiles::default();
        p.signed_in("1", "https://a.example/x", "s", None);
        p.signed_in("2", "https://a.example/x", "s", None);
        p.signed_in("3", "https://b.example", "t", Some("Clinic"));
        let names = |p: &Profiles| p.list.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&p), ["a.example", "a.example (2)", "Clinic"]);
        p.rename("2", "  Work ");
        p.rename("1", "   ");
        p.signed_in("2", "https://a.example/x", "s", None);
        assert_eq!(names(&p), ["a.example", "Work", "Clinic"], "a blank name is not taken; signing in again keeps the name");
        p.active = Some("2".into());
        p.remove("2");
        assert_eq!((names(&p), p.first().unwrap().id.as_str()), (vec!["a.example".into(), "Clinic".into()], "1"));
    }

    #[test]
    fn addresses_are_compared_without_case_or_a_last_slash() {
        assert!(same_address(" https://A.example/ ", "https://a.example"));
        assert!(!same_address("https://a.example", "https://b.example"));
    }
}
