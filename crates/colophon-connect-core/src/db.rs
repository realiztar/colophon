//! The database, as the rules see it: SQL text with numbered parameters
//! (`?1`, `?2`...), answered with rows as JSON objects. The axum server
//! answers from SQLite through rusqlite, the Worker from Cloudflare D1.
//! Keep the SQL to what both accept: D1 is SQLite, without PRAGMAs and
//! without transactions across calls (a [`Db::batch`] is one).

use std::fmt;

use serde::de::{self, DeserializeOwned, Deserializer, Visitor};

/// A row: column name to value. Name every column that is not a plain
/// column with `AS`, and keep names apart in joins.
pub type Row = serde_json::Map<String, serde_json::Value>;

/// A parameter.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
}

impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Int(v)
    }
}

impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Value::Int(i64::from(v))
    }
}

impl From<u8> for Value {
    fn from(v: u8) -> Self {
        Value::Int(i64::from(v))
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Int(i64::from(v))
    }
}

impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Value::Real(f64::from(v))
    }
}

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Text(v.to_string())
    }
}

impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Text(v)
    }
}

impl From<&String> for Value {
    fn from(v: &String) -> Self {
        Value::Text(v.clone())
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Value::Null, Into::into)
    }
}

/// Parameters, each turned into a [`Value`].
#[macro_export]
macro_rules! params {
    ($($p:expr),* $(,)?) => {
        vec![$($crate::db::Value::from($p)),*]
    };
}

/// One statement of a [`Db::batch`].
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub params: Vec<Value>,
}

impl Statement {
    pub fn new(sql: &str, params: Vec<Value>) -> Self {
        Self { sql: sql.to_string(), params }
    }
}

/// What a write did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes {
    /// Rows changed.
    pub rows: u64,
    /// The rowid of the last row inserted.
    pub last_id: i64,
}

/// The database failed; the reader sees a plain server error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbError(pub String);

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DbError {}

/// A database to keep Connect in.
// No `Send` on these futures, on purpose: D1's handle in the Worker is not
// `Send`, and the axum server runs them on a blocking thread of its own.
#[allow(async_fn_in_trait)]
pub trait Db {
    /// Every row a query gives.
    async fn query(&self, sql: &str, params: &[Value]) -> Result<Vec<Row>, DbError>;

    /// A write.
    async fn run(&self, sql: &str, params: &[Value]) -> Result<Changes, DbError>;

    /// Several writes, in order, all or none.
    async fn batch(&self, statements: &[Statement]) -> Result<Vec<Changes>, DbError>;
}

/// Every row of a query, as `T`.
pub async fn all<T: DeserializeOwned>(db: &impl Db, sql: &str, params: &[Value]) -> Result<Vec<T>, DbError> {
    db.query(sql, params)
        .await?
        .into_iter()
        .map(|row| serde_json::from_value(serde_json::Value::Object(row)).map_err(|e| DbError(e.to_string())))
        .collect()
}

/// The first row of a query, as `T`, if there is one.
pub async fn first<T: DeserializeOwned>(
    db: &impl Db,
    sql: &str,
    params: &[Value],
) -> Result<Option<T>, DbError> {
    Ok(all(db, sql, params).await?.into_iter().next())
}

/// A yes or no as SQLite keeps it, 0 or 1, read into a `bool`. Use with
/// `#[serde(deserialize_with = "flag")]`.
pub fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    struct Flag;

    impl Visitor<'_> for Flag {
        type Value = bool;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("0, 1 or a boolean")
        }

        fn visit_bool<E: de::Error>(self, v: bool) -> Result<bool, E> {
            Ok(v)
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<bool, E> {
            Ok(v != 0)
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<bool, E> {
            Ok(v != 0)
        }

        fn visit_f64<E: de::Error>(self, v: f64) -> Result<bool, E> {
            Ok(v != 0.0)
        }
    }

    d.deserialize_any(Flag)
}
