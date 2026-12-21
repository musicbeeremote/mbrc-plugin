use std::collections::BTreeSet;
use std::sync::{Condvar, Mutex};

use super::{
    ErrorCode, PlaylistFiles, Providers, V6Error, Value, editable, host_error, known_files,
    opt_str, req_str, version_of,
};
use crate::providers::PlaylistChange;

static ACTIVE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static RELEASED: Condvar = Condvar::new();

struct Permit(String);

fn path_identity(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

fn same_tracks(actual: &[String], expected: &[String]) -> bool {
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(a, b)| a == b || path_identity(a) == path_identity(b))
}

impl Permit {
    fn acquire(url: &str) -> Self {
        let key = path_identity(url);
        let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        let mut active = RELEASED
            .wait_while(active, |keys| keys.contains(&key))
            .unwrap_or_else(|e| e.into_inner());
        active.insert(key.clone());
        Self(key)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
        RELEASED.notify_all();
    }
}

pub(super) struct VersionCheck<'a>(Option<&'a str>);

impl<'a> VersionCheck<'a> {
    pub(super) fn indexed(data: &'a Value) -> Result<Self, V6Error> {
        Ok(Self(Some(req_str(data, "version")?)))
    }

    pub(super) fn optional(data: &'a Value) -> Result<Self, V6Error> {
        Ok(Self(opt_str(data, "version")?))
    }

    fn is_requested(&self) -> bool {
        self.0.is_some()
    }

    fn check(&self, paths: &[String]) -> Result<(), V6Error> {
        if self.0.is_some_and(|expected| expected != version_of(paths)) {
            return Err(stale());
        }
        Ok(())
    }
}

pub(super) struct Mutation<'a> {
    host: &'a dyn Providers,
    url: &'a str,
    before: PlaylistFiles,
    _permit: Permit,
}

pub(super) struct Editable<'a>(Mutation<'a>);

fn stale() -> V6Error {
    V6Error::new(
        ErrorCode::StaleList,
        "the playlist changed; refresh before editing",
    )
}

impl<'a> Mutation<'a> {
    pub(super) fn begin(host: &'a dyn Providers, url: &'a str) -> Result<Self, V6Error> {
        let permit = Permit::acquire(url);
        let before = known_files(host, url)?;
        Ok(Self {
            host,
            url,
            before,
            _permit: permit,
        })
    }

    pub(super) fn editable(self, check: VersionCheck<'_>) -> Result<Editable<'a>, V6Error> {
        if !editable(&self.before.kind) {
            return Err(V6Error::new(
                ErrorCode::PreconditionFailed,
                "playlist contents cannot be edited",
            ));
        }
        check.check(&self.before.paths)?;
        Ok(Editable(self))
    }

    fn apply(&self, change: PlaylistChange<'_>) -> Result<(), V6Error> {
        self.host
            .apply_playlist_change(self.url, Some(&self.before), change)
            .map_err(host_error)
    }

    fn verify(&self, expected: &[String]) -> Result<String, V6Error> {
        let actual = known_files(self.host, self.url)?;
        if actual.kind != self.before.kind || !same_tracks(&actual.paths, expected) {
            return Err(V6Error::new(
                ErrorCode::PreconditionFailed,
                "unexpected playlist contents after write; refresh before editing",
            ));
        }
        Ok(version_of(&actual.paths))
    }
}

pub(super) fn delete(
    host: &dyn Providers,
    url: &str,
    check: VersionCheck<'_>,
) -> Result<(), V6Error> {
    let _permit = Permit::acquire(url);
    let guard = match known_files(host, url) {
        Err(e) if !check.is_requested() && e.code == ErrorCode::Internal => None,
        read => Some(read?).filter(|files| check.is_requested() && editable(&files.kind)),
    };
    if let Some(files) = &guard {
        check.check(&files.paths)?;
    }
    host.apply_playlist_change(url, guard.as_ref(), PlaylistChange::Delete)
        .map_err(host_error)
}

impl Editable<'_> {
    pub(super) fn paths(&self) -> &[String] {
        &self.0.before.paths
    }

    pub(super) fn replace(self, paths: Vec<String>) -> Result<String, V6Error> {
        let edit = self.0;
        edit.apply(PlaylistChange::Replace(&paths))?;
        edit.verify(&paths)
    }

    pub(super) fn append(self, paths: Vec<String>) -> Result<String, V6Error> {
        let mut edit = self.0;
        if !paths.is_empty() {
            edit.apply(PlaylistChange::Append(&paths))?;
            edit.before.paths.extend(paths);
        }
        edit.verify(&edit.before.paths)
    }
}
