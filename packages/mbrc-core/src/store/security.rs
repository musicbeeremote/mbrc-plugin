//! The security store, `<storage>/mbrc-security.redb`: pairings, client
//! identities, power grants and Party Mode roles.
//!
//! These are the state a user set up by hand, and none of it can be rebuilt.
//! It lives apart from `mbrc.redb`, a cache the core is free to delete and
//! rebuild, so that nothing done to the cache unpairs a client.
//!
//! A file redb cannot open is never deleted or recreated here. The store comes
//! up [unavailable](SecurityDb::is_unavailable) instead: nothing is read or
//! written, pairing refuses every code, and the log names the file so the user
//! can move it aside. Losing every pairing without a trace is what this avoids.
//!
//! An install whose `mbrc.redb` still holds these tables has them copied across
//! once by [`SecurityDb::open`], which then drops them from the cache.

use redb::{
    Durability, ReadTransaction, ReadableTable, TableDefinition, TableHandle, WriteTransaction,
};

use super::{ALREADY_OPEN_WAIT, Db, file_in, open_file};

/// The security store's file name in the storage directory.
pub const SECURITY_FILE: &str = "mbrc-security.redb";

/// Paired browsers for the web remote: `id -> msgpack record`.
///
/// The record carries the hashed session token, the browser's own name for
/// itself, and when it paired and was last admitted. Hashed for the same reason
/// [`CLIENT_IDENTITIES`] is: this one really is a credential, and a token read
/// out of the file would be a working impersonation.
pub const PAIRED_BROWSERS: TableDefinition<&str, &[u8]> = TableDefinition::new("paired_browsers");
/// Per-installation client identities: `client_id -> msgpack record`.
///
/// The record carries the hashed handshake token and when the installation was
/// first and last seen. Bounded by `server::clients`, which owns the rules.
pub const CLIENT_IDENTITIES: TableDefinition<&str, &[u8]> =
    TableDefinition::new("client_identities");
/// The devices allowed to close MusicBee, sleep or shut down the PC (#108):
/// `principal key -> unix seconds allowed`. Owned by `power`.
pub const POWER_GRANTS: TableDefinition<&str, i64> = TableDefinition::new("power_grants");
/// Party Mode roles: `principal key -> role name`.
///
/// Keyed by `server::permissions::Principal::key`, which owns the format.
pub const PARTY_ROLES: TableDefinition<&str, &str> = TableDefinition::new("party_roles");

/// Markers the store keeps about itself.
const SECURITY_META: TableDefinition<&str, &[u8]> = TableDefinition::new("security_meta");
/// [`SECURITY_META`] key set once the cache's copies of the tables were taken.
const COPIED_FROM_CACHE: &str = "copied_from_cache";

/// A shared handle to the security store.
///
/// A separate type from [`Db`] so a credential table cannot be opened on the
/// cache by mistake: every owner of one takes a `SecurityDb`.
#[derive(Clone)]
pub struct SecurityDb {
    db: Db,
    unavailable: bool,
}

impl SecurityDb {
    /// Opens (or creates) `<storage_path>/mbrc-security.redb`, taking over the
    /// tables `cache` still holds. An empty path disables persistence.
    ///
    /// Any failure to open leaves the file as it is and returns an
    /// [unavailable](Self::is_unavailable) store, logged as an error.
    pub fn open(storage_path: &str, cache: &Db) -> Self {
        let Some(path) = file_in(storage_path, SECURITY_FILE) else {
            return Self::disabled();
        };
        match open_file(&path, ALREADY_OPEN_WAIT) {
            Ok(db) => {
                let store = Self {
                    db: Db::from_database(db),
                    unavailable: false,
                };
                store.take_cache_tables(cache);
                store
            }
            Err(e) => {
                tracing::error!(
                    error = %e,
                    path = %path.display(),
                    "security store could not be opened, file kept: pairing is refused and \
                     no pairing, role or power grant is loaded. Moving the file aside starts \
                     over, which unpairs every client"
                );
                Self {
                    db: Db::disabled(),
                    unavailable: true,
                }
            }
        }
    }

    /// A store with persistence off, as for an empty storage path.
    pub fn disabled() -> Self {
        Self {
            db: Db::disabled(),
            unavailable: false,
        }
    }

    /// Whether a database is open.
    pub fn is_active(&self) -> bool {
        self.db.is_active()
    }

    /// Whether a storage path was given but its file could not be opened.
    ///
    /// Unlike a disabled store, this one holds pairings nobody can read, so
    /// whatever would create a new credential refuses rather than mint one that
    /// the next start forgets.
    pub fn is_unavailable(&self) -> bool {
        self.unavailable
    }

    /// [`Db::read`] on the security store.
    pub fn read<T>(&self, f: impl FnOnce(&ReadTransaction) -> Result<T, redb::Error>) -> Option<T> {
        self.db.read(f)
    }

    /// [`Db::write`] on the security store.
    pub fn write(
        &self,
        durability: Durability,
        f: impl FnOnce(&WriteTransaction) -> Result<(), redb::Error>,
    ) {
        self.db.write(durability, f);
    }

    /// Copies the tables out of `cache` once, then drops them there.
    ///
    /// A row already in the security store wins over the cache's copy. The marker
    /// commits with the rows, so a start interrupted before the drop copies
    /// nothing twice and only retries the drop.
    fn take_cache_tables(&self, cache: &Db) {
        if !cache.is_active() {
            return;
        }
        if !self.copied_from_cache() {
            let Some(rows) = cache.read(LegacyRows::read) else {
                tracing::warn!("could not read pairings from mbrc.redb; copying them next start");
                return;
            };
            if !self
                .db
                .try_write(Durability::Immediate, |txn| rows.write(txn))
            {
                return;
            }
            if rows.count() > 0 {
                tracing::info!(
                    rows = rows.count(),
                    "copied pairings, identities, power grants and roles to {SECURITY_FILE}"
                );
            }
        }
        drop_cache_tables(cache);
    }

    fn copied_from_cache(&self) -> bool {
        self.db
            .read(|txn| match txn.open_table(SECURITY_META) {
                Ok(table) => Ok(table.get(COPIED_FROM_CACHE)?.is_some()),
                Err(redb::TableError::TableDoesNotExist(_)) => Ok(false),
                Err(e) => Err(e.into()),
            })
            .unwrap_or(false)
    }

    /// Opens a store on its own, with no cache to take tables from.
    #[cfg(test)]
    pub fn open_alone(storage_path: &str) -> Self {
        Self::open(storage_path, &Db::disabled())
    }
}

/// Every row of the four tables as the cache holds them.
#[derive(Default)]
#[cfg_attr(test, derive(Debug, PartialEq))]
struct LegacyRows {
    paired: Vec<(String, Vec<u8>)>,
    identities: Vec<(String, Vec<u8>)>,
    power: Vec<(String, i64)>,
    roles: Vec<(String, String)>,
}

impl LegacyRows {
    fn read(txn: &ReadTransaction) -> Result<Self, redb::Error> {
        Ok(Self {
            paired: rows(txn, PAIRED_BROWSERS, <[u8]>::to_vec)?,
            identities: rows(txn, CLIENT_IDENTITIES, <[u8]>::to_vec)?,
            power: rows(txn, POWER_GRANTS, |at| at)?,
            roles: rows(txn, PARTY_ROLES, str::to_owned)?,
        })
    }

    fn count(&self) -> usize {
        self.paired.len() + self.identities.len() + self.power.len() + self.roles.len()
    }

    /// Inserts every row the store does not already hold, and the marker.
    fn write(&self, txn: &WriteTransaction) -> Result<(), redb::Error> {
        {
            let mut table = txn.open_table(PAIRED_BROWSERS)?;
            for (key, value) in &self.paired {
                if table.get(key.as_str())?.is_none() {
                    table.insert(key.as_str(), value.as_slice())?;
                }
            }
        }
        {
            let mut table = txn.open_table(CLIENT_IDENTITIES)?;
            for (key, value) in &self.identities {
                if table.get(key.as_str())?.is_none() {
                    table.insert(key.as_str(), value.as_slice())?;
                }
            }
        }
        {
            let mut table = txn.open_table(POWER_GRANTS)?;
            for (key, at) in &self.power {
                if table.get(key.as_str())?.is_none() {
                    table.insert(key.as_str(), *at)?;
                }
            }
        }
        {
            let mut table = txn.open_table(PARTY_ROLES)?;
            for (key, role) in &self.roles {
                if table.get(key.as_str())?.is_none() {
                    table.insert(key.as_str(), role.as_str())?;
                }
            }
        }
        txn.open_table(SECURITY_META)?
            .insert(COPIED_FROM_CACHE, [1u8].as_slice())?;
        Ok(())
    }
}

/// Every `(key, value)` in `table`, empty when the table does not exist.
fn rows<V: redb::Value + 'static, T>(
    txn: &ReadTransaction,
    table: TableDefinition<'static, &'static str, V>,
    own: impl Fn(V::SelfType<'_>) -> T,
) -> Result<Vec<(String, T)>, redb::Error> {
    let table = match txn.open_table(table) {
        Ok(table) => table,
        Err(redb::TableError::TableDoesNotExist(_)) => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut out = Vec::new();
    for row in table.iter()? {
        let (key, value) = row?;
        out.push((key.value().to_owned(), own(value.value())));
    }
    Ok(out)
}

/// Drops the four tables from the cache, writing only when one is there.
fn drop_cache_tables(cache: &Db) {
    let present = cache
        .read(|txn| {
            let exists = |name: &str| {
                txn.list_tables()
                    .map(|mut tables| tables.any(|t| t.name() == name))
            };
            Ok(exists(PAIRED_BROWSERS.name())?
                || exists(CLIENT_IDENTITIES.name())?
                || exists(POWER_GRANTS.name())?
                || exists(PARTY_ROLES.name())?)
        })
        .unwrap_or(false);
    if !present {
        return;
    }
    let dropped = cache.try_write(Durability::Immediate, |txn| {
        txn.delete_table(PAIRED_BROWSERS)?;
        txn.delete_table(CLIENT_IDENTITIES)?;
        txn.delete_table(POWER_GRANTS)?;
        txn.delete_table(PARTY_ROLES)?;
        Ok(())
    });
    if dropped {
        tracing::info!("dropped the security tables from mbrc.redb");
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use super::*;
    use crate::test_dir::TestDir;
    use crate::web::auth::{Pairing, PairingRefused};

    const LAN: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));

    fn path(dir: &TestDir) -> &str {
        dir.to_str().unwrap()
    }

    /// Pairs one browser on a security store in `dir`, returning its token and
    /// the row written for it.
    fn pair_one(dir: &TestDir) -> (String, Vec<(String, Vec<u8>)>) {
        let store = SecurityDb::open_alone(path(dir));
        let pairing = Pairing::default();
        pairing.open(store.clone());
        let token = pairing
            .redeem(&pairing.new_code(), "phone", LAN)
            .expect("redeem")
            .token
            .reveal()
            .to_owned();
        let rows = store
            .read(|txn| rows(txn, PAIRED_BROWSERS, <[u8]>::to_vec))
            .unwrap();
        (token, rows)
    }

    /// A cache holding the tables the way an install upgraded to this build has
    /// them: the pairing `pair_one` wrote, plus one row in each other table.
    fn legacy_cache(dir: &TestDir, paired: &[(String, Vec<u8>)]) -> Db {
        let cache = Db::open(path(dir));
        fill_cache(&cache, paired);
        cache
    }

    fn fill_cache(cache: &Db, paired: &[(String, Vec<u8>)]) {
        assert!(cache.is_active());
        assert!(cache.try_write(Durability::Immediate, |txn| {
            let mut table = txn.open_table(PAIRED_BROWSERS)?;
            for (key, value) in paired {
                table.insert(key.as_str(), value.as_slice())?;
            }
            txn.open_table(CLIENT_IDENTITIES)?
                .insert("android-1", [7u8].as_slice())?;
            txn.open_table(POWER_GRANTS)?.insert("paired:x", 42)?;
            txn.open_table(PARTY_ROLES)?.insert("legacy:y", "dj")?;
            Ok(())
        }));
    }

    fn table_names(db: &Db) -> Vec<String> {
        db.read(|txn| Ok(txn.list_tables()?.map(|t| t.name().to_owned()).collect()))
            .unwrap()
    }

    fn snapshot(store: &SecurityDb) -> LegacyRows {
        store.read(LegacyRows::read).unwrap()
    }

    #[test]
    fn an_upgrade_keeps_a_browser_paired_and_empties_the_cache_tables() {
        let earlier = TestDir::new("security-earlier");
        let (token, paired) = pair_one(&earlier);
        let dir = TestDir::new("security-upgrade");
        let cache = legacy_cache(&dir, &paired);

        let store = SecurityDb::open(path(&dir), &cache);

        assert_eq!(
            snapshot(&store),
            LegacyRows {
                paired,
                identities: vec![("android-1".to_owned(), vec![7])],
                power: vec![("paired:x".to_owned(), 42)],
                roles: vec![("legacy:y".to_owned(), "dj".to_owned())],
            }
        );
        let pairing = Pairing::default();
        pairing.open(store.clone());
        assert!(pairing.is_paired(&token), "the upgrade unpaired nobody");
        let left = table_names(&cache);
        for gone in [
            PAIRED_BROWSERS.name(),
            CLIENT_IDENTITIES.name(),
            POWER_GRANTS.name(),
            PARTY_ROLES.name(),
        ] {
            assert!(
                !left.iter().any(|name| name == gone),
                "{gone} left in the cache"
            );
        }
    }

    #[test]
    fn the_cache_is_copied_once_and_never_over_a_newer_row() {
        let dir = TestDir::new("security-once");
        let cache = legacy_cache(&dir, &[]);
        let store = SecurityDb::open(path(&dir), &cache);
        store.write(Durability::Immediate, |txn| {
            txn.open_table(POWER_GRANTS)?.insert("paired:x", 99)?;
            Ok(())
        });
        drop(store);

        fill_cache(&cache, &[]);
        let store = SecurityDb::open(path(&dir), &cache);

        assert_eq!(snapshot(&store).power, [("paired:x".to_owned(), 99)]);
        assert!(
            !table_names(&cache)
                .iter()
                .any(|name| name == POWER_GRANTS.name()),
            "a second start still drops what reappears in the cache"
        );
    }

    #[test]
    fn a_cache_reset_unpairs_nobody() {
        let dir = TestDir::new("security-cache-reset");
        let token = {
            let cache = Db::open(path(&dir));
            let pairing = Pairing::default();
            pairing.open(SecurityDb::open(path(&dir), &cache));
            pairing
                .redeem(&pairing.new_code(), "phone", LAN)
                .expect("redeem")
                .token
        };
        std::fs::write(dir.join(super::super::CACHE_FILE), b"not a redb file").unwrap();

        let cache = Db::open(path(&dir));
        assert!(cache.is_active(), "the cache was recreated");
        let pairing = Pairing::default();
        pairing.open(SecurityDb::open(path(&dir), &cache));

        assert!(pairing.is_paired(token.reveal()));
    }

    #[test]
    fn an_unreadable_security_file_is_kept_and_refuses_pairing() {
        let dir = TestDir::new("security-unreadable");
        let garbage = b"not a redb file either".as_slice();
        std::fs::write(dir.join(SECURITY_FILE), garbage).unwrap();
        let cache = legacy_cache(&dir, &[]);

        let store = SecurityDb::open(path(&dir), &cache);

        assert!(store.is_unavailable());
        assert!(!store.is_active());
        assert_eq!(std::fs::read(dir.join(SECURITY_FILE)).unwrap(), garbage);
        assert!(
            table_names(&cache)
                .iter()
                .any(|name| name == POWER_GRANTS.name()),
            "the cache's copies are the only ones left, so they stay"
        );
        let pairing = Pairing::default();
        pairing.open(store);
        let refused = pairing.redeem(&pairing.new_code(), "phone", LAN);
        assert_eq!(refused.err(), Some(PairingRefused::StoreUnavailable));
    }

    #[test]
    fn a_disabled_store_is_not_unavailable() {
        let store = SecurityDb::open("", &Db::disabled());
        assert!(!store.is_active());
        assert!(!store.is_unavailable());
    }
}
