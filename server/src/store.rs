//! Connect's database for the axum server: one SQLite file through
//! rusqlite, answering the shared rules' questions ([`Db`]). The calls are
//! synchronous underneath; the server runs them on a blocking thread,
//! under a lock.

use colophon_connect_core::SCHEMA;
use colophon_connect_core::db::{Changes, Db, DbError, Row, Statement, Value};
use rusqlite::Connection;
use rusqlite::types::{ToSqlOutput, ValueRef};

#[derive(Debug)]
pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &str) -> Result<Self, rusqlite::Error> {
        let db = Connection::open(path)?;
        db.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        db.execute_batch(SCHEMA)?;
        // A database from before passwords were stretched on the device has
        // no salts: "no such column" here. It cannot be carried over.
        db.prepare("SELECT salt, secret FROM users LIMIT 0")?;
        Ok(Self { db })
    }

    fn query_now(&self, sql: &str, params: &[Value]) -> rusqlite::Result<Vec<Row>> {
        let mut statement = self.db.prepare_cached(sql)?;
        let names: Vec<String> = statement.column_names().into_iter().map(str::to_string).collect();
        let mut rows = statement.query(rusqlite::params_from_iter(params.iter().map(Param)))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let mut object = Row::new();
            for (i, name) in names.iter().enumerate() {
                object.insert(name.clone(), json(row.get_ref(i)?));
            }
            out.push(object);
        }
        Ok(out)
    }

    fn run_now(&self, sql: &str, params: &[Value]) -> rusqlite::Result<Changes> {
        let rows =
            self.db.prepare_cached(sql)?.execute(rusqlite::params_from_iter(params.iter().map(Param)))?;
        Ok(Changes { rows: rows as u64, last_id: self.db.last_insert_rowid() })
    }
}

fn failed(e: rusqlite::Error) -> DbError {
    DbError(e.to_string())
}

impl Db for Store {
    async fn query(&self, sql: &str, params: &[Value]) -> Result<Vec<Row>, DbError> {
        self.query_now(sql, params).map_err(failed)
    }

    async fn run(&self, sql: &str, params: &[Value]) -> Result<Changes, DbError> {
        self.run_now(sql, params).map_err(failed)
    }

    async fn batch(&self, statements: &[Statement]) -> Result<Vec<Changes>, DbError> {
        // The connection is behind the server's lock: nothing else uses it
        // while the transaction is open.
        let transaction = self.db.unchecked_transaction().map_err(failed)?;
        let mut changes = Vec::with_capacity(statements.len());
        for s in statements {
            changes.push(self.run_now(&s.sql, &s.params).map_err(failed)?);
        }
        transaction.commit().map_err(failed)?;
        Ok(changes)
    }
}

/// A parameter as rusqlite takes it.
struct Param<'a>(&'a Value);

impl rusqlite::ToSql for Param<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match self.0 {
            Value::Null => ToSqlOutput::Borrowed(ValueRef::Null),
            Value::Int(v) => ToSqlOutput::Borrowed(ValueRef::Integer(*v)),
            Value::Real(v) => ToSqlOutput::Borrowed(ValueRef::Real(*v)),
            Value::Text(v) => ToSqlOutput::Borrowed(ValueRef::Text(v.as_bytes())),
        })
    }
}

/// A column's value as JSON, as D1 gives it.
fn json(value: ValueRef<'_>) -> serde_json::Value {
    match value {
        ValueRef::Null => serde_json::Value::Null,
        ValueRef::Integer(v) => v.into(),
        ValueRef::Real(v) => serde_json::Number::from_f64(v).map_or(serde_json::Value::Null, Into::into),
        ValueRef::Text(v) => String::from_utf8_lossy(v).into_owned().into(),
        // The schema keeps no blobs.
        ValueRef::Blob(_) => serde_json::Value::Null,
    }
}
