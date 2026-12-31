use std::fmt;

use rusqlite::{
    ToSql,
    types::{Assign, FromSql, FromSqlError, FromSqlResult, ValueRef},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The id of a synced row or a mutation: a UUIDv7, made by whoever creates it. The id of a channel is a
/// hash instead. Stored as text, so that it can be compared with ids inside JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Id(Uuid);

impl Id {
    /// The id of the AI settings, a row that there is only one of.
    pub const NIL: Self = Self(Uuid::nil());
    /// There is only one of this row too. It has another id, because browsers often name a row by its id alone.
    pub const POSTING_TIMES: Self = Self(Uuid::from_u128(1));

    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }

    /// The same id for the same hash.
    pub fn from_hash(hash: &[u8; 32]) -> Self {
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&hash[..16]);
        Self(uuid::Builder::from_custom_bytes(bytes).into_uuid())
    }

    pub fn parse(text: &str) -> Option<Self> {
        Uuid::parse_str(text).ok().map(Self)
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        self.0.as_bytes()
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl ToSql for Id {
    fn to_sql(&self, to: Assign) -> rusqlite::Result<()> {
        self.to_string().into_sql(to)
    }
}

impl FromSql for Id {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Self::parse(value.as_str()?).ok_or(FromSqlError::InvalidType)
    }
}
