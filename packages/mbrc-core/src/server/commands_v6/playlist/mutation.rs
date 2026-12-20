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

impl Permit {
    fn acquire(url: &str) -> Self {
        let key = url.replace('/', "\\").to_lowercase();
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

    fn check_version(&self, check: VersionCheck<'_>) -> Result<(), V6Error> {
        if check
            .0
            .is_some_and(|expected| expected != version_of(&self.before.paths))
        {
            return Err(stale());
        }
        Ok(())
    }

    pub(super) fn editable(self, check: VersionCheck<'_>) -> Result<Editable<'a>, V6Error> {
        if !editable(&self.before.kind) {
            return Err(V6Error::new(
                ErrorCode::PreconditionFailed,
                "playlist contents cannot be edited",
            ));
        }
        self.check_version(check)?;
        Ok(Editable(self))
    }

    fn apply(&self, change: PlaylistChange<'_>) -> Result<(), V6Error> {
        self.host
            .apply_playlist_change(self.url, &self.before, change)
            .map_err(host_error)
    }

    pub(super) fn delete(self, check: VersionCheck<'_>) -> Result<(), V6Error> {
        self.check_version(check)?;
        self.apply(PlaylistChange::Delete)
    }

    fn verify(&self, expected: &[String]) -> Result<String, V6Error> {
        let actual = known_files(self.host, self.url)?;
        if actual.kind != self.before.kind || actual.paths != expected {
            return Err(V6Error::new(
                ErrorCode::PreconditionFailed,
                "unexpected playlist contents after write; refresh before editing",
            ));
        }
        Ok(version_of(&actual.paths))
    }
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
