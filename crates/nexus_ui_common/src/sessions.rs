//! Which profile is on screen, and its engine. Switching starts a new session: what an earlier one still has under way is
//! no longer `is_current`, so its answer is dropped instead of drawn.
//!
//! A request already sent is left to finish rather than aborted. Aborting a token refresh would lose the new refresh token,
//! and the server treats a later use of the old one as theft.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard, PoisonError, Weak};

use nexus_engine::Engine;
use tokio::sync::Mutex;

pub type Shared = Arc<Mutex<Engine>>;

#[derive(Clone)]
pub struct Session {
    number: u64,
    pub profile: String,
    pub engine: Shared,
}

pub struct Sessions {
    make: Box<dyn Fn(&str) -> Engine + Send + Sync>,
    inner: StdMutex<Inner>,
}

struct Inner {
    current: Session,
    /// Engines that may still be finishing a request. Going back to such a profile must reuse its engine: two engines
    /// refreshing one sign-in would look like theft too.
    alive: HashMap<String, Weak<Mutex<Engine>>>,
}

pub fn lock<T>(mutex: &StdMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Sessions {
    pub fn new(profile: &str, make: impl Fn(&str) -> Engine + Send + Sync + 'static) -> Self {
        let engine = Arc::new(Mutex::new(make(profile)));
        let alive = HashMap::from([(profile.to_string(), Arc::downgrade(&engine))]);
        let current = Session { number: 0, profile: profile.into(), engine };
        Self { make: Box::new(make), inner: StdMutex::new(Inner { current, alive }) }
    }

    pub fn start(&self, profile: &str) -> Session {
        let mut inner = lock(&self.inner);
        let number = inner.current.number + 1;
        let held = inner.alive.get(profile).and_then(Weak::upgrade);
        let engine = held.unwrap_or_else(|| Arc::new(Mutex::new((self.make)(profile))));
        inner.current = Session { number, profile: profile.into(), engine: engine.clone() };
        inner.alive.retain(|_, e| e.strong_count() > 0);
        inner.alive.insert(profile.into(), Arc::downgrade(&engine));
        inner.current.clone()
    }

    pub fn current(&self) -> Session {
        lock(&self.inner).current.clone()
    }

    pub fn is_current(&self, session: &Session) -> bool {
        lock(&self.inner).current.number == session.number
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_client::DeviceInfo;
    use nexus_protocol::ClientDescriptor;
    use nexus_testkit::{FixedClock, MemorySecrets};

    fn sessions() -> Sessions {
        Sessions::new("a", |profile| {
            let descriptor = ClientDescriptor { target: "t".into(), client_version: semver::Version::new(0, 1, 0), widgets_hash: "h".into(), protocol: 1 };
            let info = DeviceInfo { name: "t".into(), platform: "t".into(), app_version: "0".into() };
            Engine::new(descriptor, crate::caps(), info, Arc::new(MemorySecrets::default()), profile, Arc::new(FixedClock::new(0)))
        })
    }

    #[test]
    fn what_an_earlier_profile_still_has_under_way_is_not_current() {
        let s = sessions();
        let a = s.current();
        let b = s.start("b");
        assert!(!s.is_current(&a) && s.is_current(&b));
        assert!(!Arc::ptr_eq(&a.engine, &b.engine));
        // Back to the first while its request is still running: same engine, and the old answer stays unwanted.
        let again = s.start("a");
        assert!(Arc::ptr_eq(&a.engine, &again.engine));
        assert!(!s.is_current(&a) && s.is_current(&again));
    }

    #[test]
    fn an_idle_engine_goes_with_its_profile() {
        let s = sessions();
        let old = Arc::downgrade(&s.current().engine);
        s.start("b");
        assert!(old.upgrade().is_none(), "its pages and cached rows are gone");
    }
}
