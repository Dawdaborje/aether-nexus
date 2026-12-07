//! The offline read cache's rules (architecture.md section 9): every call names a scope, nothing reads across scopes, a
//! snapshot is never served past its expiry or while its scope is locked, a denial removes a page's snapshots, and the
//! total size stays under a cap (expired first, then least recently used). No dependencies, no I/O.
//!
//! shortcut: memory only. SQLite storage with encryption (section 9.2) goes behind this same API once the crates can be
//! fetched; until then nothing is persisted, which also satisfies NXS-SEC-33 (`restricted` data is memory only) for free.
//! Add a persisting backend before step 6 ships offline reads.

use std::collections::HashMap;

/// Longest a snapshot may live whatever the page asks for (section 9.4), and the default.
pub const MAX_AGE_CEILING: u64 = 7 * 24 * 3600;
pub const DEFAULT_MAX_AGE: u64 = 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Scope(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub page: String,
    pub source: String,
    pub params_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub body: Vec<u8>,
    pub etag: Option<String>,
    pub fetched_at: u64,
}

struct Entry {
    snap: Snapshot,
    expires_at: u64,
    used: u64, // a counter, not a time: orders recent use even within one second
}

#[derive(Default)]
struct ScopeData {
    locked: bool,
    entries: HashMap<Key, Entry>,
}

pub struct Cache {
    cap_bytes: usize,
    tick: u64,
    scopes: HashMap<Scope, ScopeData>,
}

/// Overwrite before dropping so the bytes do not linger in freed memory (section 9.3). Best effort: the allocator may have
/// copied a `Vec` before; a persisting backend must do this to key material instead.
fn wipe(entries: HashMap<Key, Entry>) {
    for mut e in entries.into_values() {
        e.snap.body.iter_mut().for_each(|b| *b = 0);
    }
}

impl Cache {
    pub fn new(cap_bytes: usize) -> Self {
        Self { cap_bytes, tick: 0, scopes: HashMap::new() }
    }

    fn size(&self) -> usize {
        self.scopes.values().flat_map(|s| s.entries.values()).map(|e| e.snap.body.len()).sum()
    }

    /// Store a snapshot, replacing the one under the same key. `max_age` is clamped to the ceiling. A locked scope refuses.
    pub fn put(&mut self, scope: &Scope, key: Key, snap: Snapshot, max_age: Option<u64>, now: u64) -> bool {
        let age = max_age.unwrap_or(DEFAULT_MAX_AGE).min(MAX_AGE_CEILING);
        if snap.body.len() > self.cap_bytes || self.scopes.get(scope).is_some_and(|s| s.locked) {
            return false;
        }
        self.tick += 1;
        let entry = Entry { snap, expires_at: now.saturating_add(age), used: self.tick };
        self.scopes.entry(scope.clone()).or_default().entries.insert(key, entry);
        self.evict(now);
        true
    }

    /// The snapshot, or `None` when absent, expired or the scope is locked. Expired ones are removed on the way.
    pub fn get(&mut self, scope: &Scope, key: &Key, now: u64) -> Option<Snapshot> {
        self.tick += 1;
        let tick = self.tick;
        let data = self.scopes.get_mut(scope).filter(|s| !s.locked)?;
        let entry = data.entries.get_mut(key)?;
        if entry.expires_at <= now {
            data.entries.remove(key);
            return None;
        }
        entry.used = tick;
        Some(entry.snap.clone())
    }

    /// Drop expired entries, then least recently used ones until under the cap.
    fn evict(&mut self, now: u64) {
        for s in self.scopes.values_mut() {
            s.entries.retain(|_, e| e.expires_at > now);
        }
        while self.size() > self.cap_bytes {
            let oldest = self
                .scopes
                .iter()
                .flat_map(|(sc, s)| s.entries.iter().map(move |(k, e)| (e.used, sc.clone(), k.clone())))
                .min_by_key(|(used, ..)| *used);
            let Some((_, sc, k)) = oldest else { break };
            log::debug!("cache full: evicting {}/{}", k.page, k.source);
            self.scopes.get_mut(&sc).and_then(|s| s.entries.remove(&k));
        }
    }

    /// A `403`/`404` for a page: its snapshots go, and are never served again (section 10).
    pub fn forget_page(&mut self, scope: &Scope, page: &str) {
        if let Some(s) = self.scopes.get_mut(scope) {
            s.entries.retain(|k, _| k.page != page);
        }
    }

    /// Account or organization switch: nothing is shown until `unlock` (which the app calls after re-authentication).
    pub fn lock(&mut self, scope: &Scope) {
        self.scopes.entry(scope.clone()).or_default().locked = true;
    }

    pub fn unlock(&mut self, scope: &Scope) {
        if let Some(s) = self.scopes.get_mut(scope) {
            s.locked = false;
        }
    }

    /// Sign-out or server removal: everything of the scope is wiped and forgotten.
    pub fn delete_scope(&mut self, scope: &Scope) {
        if let Some(s) = self.scopes.remove(scope) {
            log::debug!("cache scope deleted ({} snapshots)", s.entries.len());
            wipe(s.entries);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(page: &str) -> Key {
        Key { page: page.into(), source: "rows".into(), params_hash: "".into() }
    }
    fn snap(n: usize) -> Snapshot {
        Snapshot { body: vec![7; n], etag: None, fetched_at: 0 }
    }
    fn scope(s: &str) -> Scope {
        Scope(s.into())
    }

    #[test]
    fn scopes_do_not_see_each_other() {
        let mut c = Cache::new(100);
        c.put(&scope("a"), key("p"), snap(1), None, 0);
        assert!(c.get(&scope("a"), &key("p"), 1).is_some());
        assert!(c.get(&scope("b"), &key("p"), 1).is_none());
    }

    #[test]
    fn expiry_and_ceiling() {
        let mut c = Cache::new(100);
        c.put(&scope("a"), key("p"), snap(1), Some(10), 0);
        assert!(c.get(&scope("a"), &key("p"), 9).is_some());
        assert!(c.get(&scope("a"), &key("p"), 10).is_none());
        // A page asking for a year gets a week.
        c.put(&scope("a"), key("q"), snap(1), Some(365 * 24 * 3600), 0);
        assert!(c.get(&scope("a"), &key("q"), MAX_AGE_CEILING - 1).is_some());
        assert!(c.get(&scope("a"), &key("q"), MAX_AGE_CEILING).is_none());
    }

    #[test]
    fn least_recently_used_goes_first() {
        let mut c = Cache::new(10);
        c.put(&scope("a"), key("old"), snap(5), None, 0);
        c.put(&scope("a"), key("new"), snap(5), None, 0);
        c.get(&scope("a"), &key("old"), 1); // old is now the more recently used
        c.put(&scope("a"), key("third"), snap(5), None, 1);
        assert!(c.get(&scope("a"), &key("new"), 2).is_none());
        assert!(c.get(&scope("a"), &key("old"), 2).is_some());
        assert!(!c.put(&scope("a"), key("huge"), snap(11), None, 2), "bigger than the cap is refused");
    }

    #[test]
    fn denial_lock_and_delete() {
        let mut c = Cache::new(100);
        let a = scope("a");
        c.put(&a, key("p"), snap(1), None, 0);
        c.put(&a, key("q"), snap(1), None, 0);
        c.forget_page(&a, "p");
        assert!(c.get(&a, &key("p"), 1).is_none() && c.get(&a, &key("q"), 1).is_some());
        c.lock(&a);
        assert!(c.get(&a, &key("q"), 1).is_none());
        assert!(!c.put(&a, key("r"), snap(1), None, 1), "a locked scope takes nothing");
        c.unlock(&a);
        assert!(c.get(&a, &key("q"), 1).is_some());
        c.delete_scope(&a);
        assert!(c.get(&a, &key("q"), 1).is_none());
    }
}
