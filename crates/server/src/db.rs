use std::{
    fs::{DirBuilder, File, Permissions, TryLockError},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::Arc,
};

use anyhow::{Context, bail};
use rusqlite::{
    Connection, ToSql,
    types::{Assign, FromSql, FromSqlError, FromSqlResult, ValueRef},
};
use serde::{
    Serialize,
    de::{
        DeserializeOwned, IntoDeserializer,
        value::{self, StrDeserializer},
    },
};
use tokio::sync::Mutex;

use crate::auth::check_session;

/// Applied in order. `PRAGMA user_version` counts how many of them a database already has, so never
/// change or remove an entry that was released.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_auth.sql"),
    include_str!("../migrations/002_sync.sql"),
    include_str!("../migrations/003_publishing.sql"),
    include_str!("../migrations/004_ai.sql"),
    include_str!("../migrations/005_agents.sql"),
    include_str!("../migrations/006_accounts.sql"),
    include_str!("../migrations/007_drafts.sql"),
    include_str!("../migrations/008_posting_times.sql"),
    include_str!("../migrations/009_edited.sql"),
    include_str!("../migrations/010_people.sql"),
    include_str!("../migrations/011_notifications.sql"),
    include_str!("../migrations/012_groups.sql"),
];

/// Keeps every other Piggy out of `data_dir` while the file is open. The system closes it when this process ends, even if
/// it is killed, and the programs that it starts do not get it.
pub fn lock(data_dir: &Path) -> anyhow::Result<File> {
    create_dir(data_dir)?;
    let path = data_dir.join("piggy.lock");
    let file = File::options()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => bail!(
            "another Piggy is using the data directory {}. Stop it first, or choose another directory with --data-dir",
            data_dir.display()
        ),
        Err(TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("cannot lock {}", path.display()))
        }
    }
}

/// Only the current user can read it.
fn create_dir(data_dir: &Path) -> anyhow::Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(data_dir)
        .with_context(|| format!("cannot create {}", data_dir.display()))?;
    // Refuse instead of changing the mode: it could be a directory that others need, like /tmp.
    if data_dir.metadata()?.permissions().mode() & 0o077 != 0 {
        bail!(
            "other users can access the data directory. Run `chmod 700 {}`, or choose another directory",
            data_dir.display()
        );
    }
    Ok(())
}

/// Opens the database in `data_dir`, and creates both if needed. Only the current user can read them.
pub fn open(data_dir: &Path) -> anyhow::Result<Connection> {
    create_dir(data_dir)?;
    let path = data_dir.join("piggy.db");
    // SQLite gives its -wal and -shm files the mode of the database file.
    File::options()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|file| file.set_permissions(Permissions::from_mode(0o600)))
        .with_context(|| format!("cannot open {}", path.display()))?;
    let mut conn = Connection::open(&path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    migrate(&mut conn, MIGRATIONS)?;
    Ok(conn)
}

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn new(conn: Connection) -> Self {
        Self(Arc::new(Mutex::new(conn)))
    }

    /// Runs `work` on a thread where it may block.
    pub async fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        // Waiting here and not on the other thread lets a shutdown drop the requests in the queue.
        let mut conn = self.0.clone().lock_owned().await;
        // Now nobody else can end the session.
        check_session()?;
        Ok(tokio::task::spawn_blocking(move || work(&mut conn)).await??)
    }
}

/// A column that holds JSON.
pub struct Json<T>(pub T);

impl<T: Serialize> ToSql for Json<T> {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let json = serde_json::to_string(&self.0)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        json.into_sql(to)
    }
}

impl<T: DeserializeOwned> FromSql for Json<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(Self)
            .map_err(FromSqlError::other)
    }
}

/// A column that holds the name of an enum variant, as it is in JSON.
pub struct Name<T>(pub T);

impl<T: Serialize> ToSql for Name<T> {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        let name = serde_json::to_value(&self.0)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        name.as_str().to_sql(to)
    }
}

impl<T: DeserializeOwned> FromSql for Name<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let name: StrDeserializer<value::Error> = value.as_str()?.into_deserializer();
        T::deserialize(name).map(Self).map_err(FromSqlError::other)
    }
}

fn migrate(conn: &mut Connection, migrations: &[&str]) -> anyhow::Result<()> {
    let applied: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if applied as usize > migrations.len() {
        bail!("this database was used by a newer version of Piggy. Update Piggy to open it");
    }
    for (version, migration) in (1_u32..).zip(migrations).skip(applied as usize) {
        let transaction = conn.transaction()?;
        transaction
            .execute_batch(migration)
            .with_context(|| format!("database migration {version} failed"))?;
        transaction.pragma_update(None, "user_version", version)?;
        transaction.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        path.metadata().unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn only_the_current_user_can_read_the_data() {
        let parent = tempfile::tempdir().unwrap();
        let data_dir = parent.path().join("data");
        let _conn = open(&data_dir).unwrap();
        assert_eq!(mode(&data_dir), 0o700);
        for file in ["piggy.db", "piggy.db-wal", "piggy.db-shm"] {
            assert_eq!(mode(&data_dir.join(file)), 0o600, "{file}");
        }
    }

    #[test]
    fn a_data_directory_that_others_can_read_is_refused() {
        let data_dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(data_dir.path(), Permissions::from_mode(0o755)).unwrap();
        assert!(open(data_dir.path()).is_err());
        assert_eq!(mode(data_dir.path()), 0o755);
    }

    #[test]
    fn only_one_piggy_can_use_a_data_directory() {
        let parent = tempfile::tempdir().unwrap();
        let data_dir = parent.path().join("data");
        let _first = lock(&data_dir).unwrap();
        assert_eq!(mode(&data_dir), 0o700);
        let error = lock(&data_dir).unwrap_err().to_string();
        assert!(error.starts_with("another Piggy is using"), "{error}");
        lock(&parent.path().join("other")).unwrap();
    }

    #[test]
    fn migrations_run_once_and_a_failed_one_leaves_no_trace() {
        let mut conn = Connection::open_in_memory().unwrap();
        let first = "CREATE TABLE a (x)";
        migrate(&mut conn, &[first]).unwrap();
        migrate(&mut conn, &[first, "CREATE TABLE b (x)"]).unwrap();

        let broken = "CREATE TABLE c (x); INSERT INTO missing VALUES (1)";
        migrate(&mut conn, &[first, "CREATE TABLE b (x)", broken]).unwrap_err();
        assert!(conn.table_exists(None, "b").unwrap());
        assert!(!conn.table_exists(None, "c").unwrap());
        let version: u32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 2);
    }

    #[test]
    fn a_database_from_a_newer_version_is_refused() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
        assert!(migrate(&mut conn, &["CREATE TABLE a (x)"]).is_err());
    }
}
