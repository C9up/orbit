//! `AtlasDb`: the SQLite driver of @c9up/atlas in the app (its
//! `engines.rn.ts`). It answers as atlas's Node driver, `atlas-db`, does: rows
//! as JSON text, each value by its column's declared type, errors that start
//! with atlas's code and SQLite's own (`E_ATLAS_QUERY_FAILED: [2067] …`).
//!
//! A database has two connections, each with a thread: one for its statements,
//! one for its transactions, one transaction at a time.

use std::collections::HashMap;
use std::fmt::Write;
use std::fs::File;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::prelude::{Engine, BASE64_STANDARD};
use rusqlite::fallible_iterator::FallibleIterator;
use rusqlite::types::{Value as Cell, ValueRef};
use rusqlite::{params_from_iter, Batch, Connection, OpenFlags, TransactionBehavior};
use serde_json::{json, Value};

use crate::folders;
use crate::modules::{no_method, Answer, Failure, Module, Settle};
use crate::sqlite;
use crate::worker::Worker;

/// One connection and the thread that uses it.
#[derive(Clone)]
struct Lane {
    worker: Arc<Worker>,
    connection: Arc<Mutex<Option<Connection>>>,
}

impl Lane {
    fn new() -> Result<Lane, Failure> {
        let worker = Worker::new("orbit-atlas").map_err(|error| refused(&error.to_string()))?;
        Ok(Lane {
            worker: Arc::new(worker),
            connection: Arc::default(),
        })
    }

    /// Run `work` on the connection, after what was asked before.
    fn run(
        &self,
        settle: Settle,
        work: impl FnOnce(&mut Option<Connection>) -> Answer + Send + 'static,
    ) {
        let connection = Arc::clone(&self.connection);
        self.worker
            .run(move || work(&mut lock(&connection)), settle);
    }
}

struct Database {
    place: Arc<Place>,
    statements: Lane,
    transactions: Lane,
}

#[derive(Clone)]
enum Handle {
    Database(Arc<Database>),
    Transaction(Lane),
}

#[derive(Default)]
struct Open {
    last: u64,
    handles: HashMap<u64, Handle>,
    locks: HashMap<u64, Option<File>>,
}

impl Open {
    fn id(&mut self) -> u64 {
        self.last += 1;
        self.last * 2
    }

    /// An odd id is a transaction's, to say what is over once it is.
    fn add(&mut self, handle: Handle) -> Value {
        let id = self.id() + u64::from(matches!(handle, Handle::Transaction(_)));
        self.handles.insert(id, handle);
        json!(id)
    }
}

#[derive(Default)]
pub struct Atlas {
    open: Arc<Mutex<Open>>,
}

const METHODS: [&str; 10] = [
    "connect", "query", "execute", "batch", "begin", "commit", "rollback", "close", "lock",
    "unlock",
];

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// atlas reads the code its message starts with.
fn failure(message: impl Into<String>) -> Failure {
    Failure::new("E_ORBIT_ATLAS_FAILED", message)
}

fn refused(message: &str) -> Failure {
    failure(format!("E_ATLAS_CONNECTION_FAILED: {message}"))
}

fn finished() -> Failure {
    failure("E_ATLAS_TRANSACTION_FINISHED: transaction already finished")
}

fn closed() -> Failure {
    refused("the database is closed")
}

/// SQLite's extended code in brackets, as `atlas-db` writes it.
fn failed(context: &str, error: &rusqlite::Error) -> Failure {
    use rusqlite::Error;
    match error {
        Error::SqliteFailure(cause, _) => failure(format!(
            "E_ATLAS_QUERY_FAILED: [{}] {context}: {error}",
            cause.extended_code
        )),
        Error::SqlInputError { error: cause, .. } => failure(format!(
            "E_ATLAS_QUERY_FAILED: [{}] {context}: {error}",
            cause.extended_code
        )),
        Error::InvalidParameterCount(..) | Error::ToSqlConversionFailure(_) => {
            failure(format!("E_ATLAS_INVALID_BINDING: {context}: {error}"))
        }
        _ => failure(format!("E_ATLAS_QUERY_FAILED: {context}: {error}")),
    }
}

impl Module for Atlas {
    fn promises(&self) -> &'static [&'static str] {
        &METHODS
    }

    fn start(&self, method: usize, args: Vec<Value>, settle: Settle) {
        if let Err((settle, failure)) = self.answer(method, args, settle) {
            settle(Err(failure));
        }
    }
}

impl Atlas {
    /// The settle function comes back with what fails before any thread has it.
    fn answer(
        &self,
        method: usize,
        args: Vec<Value>,
        settle: Settle,
    ) -> Result<(), (Settle, Failure)> {
        let method = METHODS.get(method).copied().unwrap_or("");
        let id = args.first().and_then(Value::as_u64).unwrap_or(0);
        match method {
            "connect" => return self.connect(&args, settle),
            "lock" => return self.lock(&args, settle),
            "unlock" => {
                lock(&self.open).locks.remove(&id);
                settle(Ok(Value::Null));
                return Ok(());
            }
            _ => {}
        }
        let handle = lock(&self.open).handles.get(&id).cloned();
        match (method, handle) {
            ("query" | "execute", Some(handle)) => {
                let lane = match handle {
                    Handle::Database(database) => database.statements.clone(),
                    Handle::Transaction(lane) => lane,
                };
                lane.run(settle, move |connection| {
                    let connection = connection.as_ref().ok_or_else(closed)?;
                    let sql = args.get(1).and_then(Value::as_str).unwrap_or("");
                    let params = parameters(args.get(2))?;
                    if method == "query" {
                        query(connection, sql, &params).map(Value::String)
                    } else {
                        let changed = execute(connection, sql, &params)?;
                        let last = connection.last_insert_rowid();
                        let done = json!({ "rows_affected": changed, "last_insert_id": last });
                        Ok(Value::String(done.to_string()))
                    }
                });
            }
            ("batch", Some(Handle::Database(database))) => {
                database.statements.run(settle, move |connection| {
                    batch(connection.as_mut().ok_or_else(closed)?, &args)
                });
            }
            ("begin", Some(Handle::Database(database))) => self.begin(&database, &args, settle),
            ("commit" | "rollback", Some(Handle::Transaction(lane))) => {
                lock(&self.open).handles.remove(&id);
                lane.run(settle, move |connection| {
                    let connection = connection.as_ref().ok_or_else(closed)?;
                    end(connection, method == "commit")
                });
            }
            ("close", Some(Handle::Database(database))) => {
                {
                    let mut open = lock(&self.open);
                    open.handles.remove(&id);
                    // A transaction under way is undone with its connection.
                    let lane = &database.transactions.connection;
                    open.handles.retain(|_, handle| match handle {
                        Handle::Transaction(other) => !Arc::ptr_eq(&other.connection, lane),
                        Handle::Database(_) => true,
                    });
                }
                let statements = database.statements.clone();
                database.transactions.run(
                    Box::new(move |_| {
                        statements.run(settle, |connection| {
                            drop(connection.take());
                            Ok(Value::Null)
                        });
                    }),
                    |connection| {
                        drop(connection.take());
                        Ok(Value::Null)
                    },
                );
            }
            // As closing a pool twice.
            ("close", None) => settle(Ok(Value::Null)),
            (_, None) => {
                let over = if id % 2 == 1 { finished() } else { closed() };
                return Err((settle, over));
            }
            _ => return Err((settle, no_method())),
        }
        Ok(())
    }

    fn connect(&self, args: &[Value], settle: Settle) -> Result<(), (Settle, Failure)> {
        let made = (|| {
            let place = Place::new(args.first(), args.get(1))?;
            Ok(Database {
                place: Arc::new(place),
                statements: Lane::new()?,
                transactions: Lane::new()?,
            })
        })();
        let database = match made {
            Ok(database) => Arc::new(database),
            Err(failure) => return Err((settle, failure)),
        };
        let open = Arc::clone(&self.open);
        let lane = database.statements.clone();
        lane.run(settle, move |connection| {
            *connection = Some(database.place.connect()?);
            Ok(lock(&open).add(Handle::Database(database)))
        });
        Ok(())
    }

    fn begin(&self, database: &Database, args: &[Value], settle: Settle) {
        let level = args.get(1).and_then(Value::as_str).map(str::to_owned);
        let place = Arc::clone(&database.place);
        let open = Arc::clone(&self.open);
        let lane = database.transactions.clone();
        let own = lane.clone();
        lane.run(settle, move |connection| {
            level.as_deref().map_or(Ok(()), known_level)?;
            if connection.is_none() {
                *connection = Some(place.connect()?);
            }
            // The write lock at once: SQLite refuses it, whatever the busy
            // timeout, to one that read before another wrote.
            connection
                .as_ref()
                .ok_or_else(closed)?
                .execute_batch("BEGIN IMMEDIATE")
                .map_err(|error| failed("BEGIN failed", &error))?;
            Ok(lock(&open).add(Handle::Transaction(own)))
        });
    }

    /// The system's own lock on a file: it ends with the process that has it.
    fn lock(&self, args: &[Value], settle: Settle) -> Result<(), (Settle, Failure)> {
        let name = args.first().and_then(Value::as_str).unwrap_or("");
        let file = match file(name) {
            Ok(file) => file,
            Err(failure) => return Err((settle, failure)),
        };
        let lane = match Lane::new() {
            Ok(lane) => lane,
            Err(failure) => return Err((settle, failure)),
        };
        let open = Arc::clone(&self.open);
        lane.run(settle, move |_| {
            let held = match file {
                None => None,
                Some(mut path) => {
                    path.as_mut_os_string().push(".lock");
                    let held = File::create(&path)
                        .and_then(|file| file.lock().map(|()| file))
                        .map_err(|error| refused(&format!("Lock failed: {error}")))?;
                    Some(held)
                }
            };
            let mut open = lock(&open);
            let id = open.id();
            open.locks.insert(id, held);
            Ok(json!(id))
        });
        Ok(())
    }
}

/// The file of the database `name`, in a folder that is there; None for one in
/// memory.
fn file(name: &str) -> Result<Option<std::path::PathBuf>, Failure> {
    if name == ":memory:" {
        return Ok(None);
    }
    if !folders::is_name(name) {
        return Err(failure(format!(
            "E_ATLAS_INVALID_CONNECTION_CONFIG: {name:?} is not a file's name"
        )));
    }
    let folder = folders::data("databases").map_err(|failure| refused(&failure.message))?;
    folders::make(&folder).map_err(|error| refused(&error.to_string()))?;
    Ok(Some(folder.join(name)))
}

/// Where a database is, for each of its connections.
struct Place {
    path: std::path::PathBuf,
    memory: bool,
    pragmas: Vec<(String, String)>,
}

impl Place {
    /// `url`: `sqlite:` and a file's name, or `sqlite::memory:`.
    fn new(url: Option<&Value>, pragmas: Option<&Value>) -> Result<Place, Failure> {
        static MEMORIES: AtomicU64 = AtomicU64::new(0);
        let url = url.and_then(Value::as_str).unwrap_or("");
        let name = url.strip_prefix("sqlite:").ok_or_else(|| {
            failure(
                "E_UNSUPPORTED_CLIENT: an orbit app's database is a SQLite file: sqlite:<its name>",
            )
        })?;
        let found = file(name.strip_prefix("//").unwrap_or(name))?;
        let memory = found.is_none();
        // One memory that both connections share. Unlike a file (WAL), it is not
        // read while a transaction is open: a statement outside one waits.
        let path = found.unwrap_or_else(|| {
            let n = MEMORIES.fetch_add(1, Ordering::Relaxed);
            format!("file:/orbit-atlas-{n}?vfs=memdb").into()
        });
        let word = |value: &Value| {
            let word = value.as_str().unwrap_or("");
            let plain =
                !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            plain.then(|| word.to_owned()).ok_or_else(|| {
                failure(format!(
                    "E_ATLAS_INVALID_PRAGMA: Invalid sqlite pragma: {word:?}"
                ))
            })
        };
        let pragmas = pragmas
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|pair| Ok((word(&pair[0])?, word(&pair[1])?)))
            .collect::<Result<_, Failure>>()?;
        Ok(Place {
            path,
            memory,
            pragmas,
        })
    }

    fn connect(&self) -> Result<Connection, Failure> {
        let refused =
            |error: rusqlite::Error| refused(&format!("Database connection failed: {error}"));
        let connection = if self.memory {
            Connection::open(&self.path)
        } else {
            // Its path is a path, never a URI.
            let flags = OpenFlags::default() & !OpenFlags::SQLITE_OPEN_URI;
            Connection::open_with_flags(&self.path, flags)
        }
        .map_err(refused)?;
        sqlite::settings(&connection).map_err(|error| self::refused(&error.message))?;
        for (name, value) in &self.pragmas {
            // One may answer with its new value.
            connection
                .execute_batch(&format!("PRAGMA {name} = {value}"))
                .map_err(refused)?;
        }
        connection.set_prepared_statement_cache_capacity(64);
        Ok(connection)
    }
}

/// SQLite has one, serializable: any that atlas knows is granted.
fn known_level(level: &str) -> Result<(), Failure> {
    const LEVELS: [&str; 4] = [
        "read uncommitted",
        "read committed",
        "repeatable read",
        "serializable",
    ];
    if LEVELS.contains(&level.trim().to_ascii_lowercase().as_str()) {
        return Ok(());
    }
    Err(failure(format!(
        "E_ATLAS_INVALID_ISOLATION_LEVEL: Unknown isolation level '{level}' (expected: {})",
        LEVELS.join(" | ")
    )))
}

fn end(connection: &Connection, commit: bool) -> Answer {
    // SQLite ended it by itself on some failures (a full disk).
    if connection.is_autocommit() {
        return if commit {
            Err(failure(
                "E_ATLAS_TRANSACTION_ABORTED: SQLite undid the transaction after a failure",
            ))
        } else {
            Ok(Value::Null)
        };
    }
    let ended = if commit {
        connection
            .execute_batch("COMMIT")
            .map_err(|error| failed("COMMIT failed", &error))
    } else {
        Ok(())
    };
    // A refused COMMIT leaves it open: the next one could not begin.
    if !connection.is_autocommit() {
        let undone = connection.execute_batch("ROLLBACK");
        if ended.is_ok() {
            undone.map_err(|error| failed("ROLLBACK failed", &error))?;
        }
    }
    ended.map(|()| Value::Null)
}

/// `[handle, json]`, the JSON of `[[sql, params], …]`: all of them or none.
fn batch(connection: &mut Connection, args: &[Value]) -> Answer {
    let text = args.get(1).and_then(Value::as_str).unwrap_or("[]");
    let statements: Vec<(String, Vec<Value>)> = serde_json::from_str(text)
        .map_err(|error| failure(format!("E_ATLAS_INTERNAL: Invalid batch JSON: {error}")))?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| failed("BEGIN failed", &error))?;
    let mut changed = 0;
    for (sql, params) in &statements {
        changed += execute(&transaction, sql, &cells(params))?;
    }
    transaction
        .commit()
        .map_err(|error| failed("COMMIT failed", &error))?;
    Ok(json!(changed))
}

/// How many rows it changed, those of its triggers left out.
fn execute(connection: &Connection, sql: &str, params: &[Cell]) -> Result<u64, Failure> {
    let failed = |error| failed("Execute failed", &error);
    if params.is_empty() {
        // Without parameters it may be several, as a migration's raw SQL is.
        let mut changed = 0;
        let mut batch = Batch::new(connection, sql);
        while let Some(mut statement) = batch.next().map_err(failed)? {
            changed += sqlite::finish(connection, &mut statement, []).map_err(failed)?;
        }
        return Ok(changed);
    }
    let mut statement = connection.prepare_cached(sql).map_err(failed)?;
    sqlite::finish(connection, &mut statement, params_from_iter(params)).map_err(failed)
}

/// What a column's declared type says of its values, as `atlas-db` reads it.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Bool,
    Blob,
    Any,
}

fn kind(declared: Option<&str>) -> Kind {
    match declared.unwrap_or("").to_ascii_uppercase().as_str() {
        "BOOLEAN" | "BOOL" => Kind::Bool,
        "BLOB" => Kind::Blob,
        _ => Kind::Any,
    }
}

/// The rows, each a JSON object by column name.
fn query(connection: &Connection, sql: &str, params: &[Cell]) -> Result<String, Failure> {
    let failed = |error| failed("Query failed", &error);
    let mut statement = connection.prepare_cached(sql).map_err(failed)?;
    let columns: Vec<(String, Kind)> = statement
        .columns()
        .map(|column| (json!(column.name()).to_string(), kind(column.decl_type())))
        .collect();
    let mut rows = statement.query(params_from_iter(params)).map_err(failed)?;
    let mut out = String::from("[");
    while let Some(row) = rows.next().map_err(failed)? {
        out.push_str(if out.len() > 1 { ",{" } else { "{" });
        for (at, (name, kind)) in columns.iter().enumerate() {
            let comma = if at > 0 { "," } else { "" };
            let value = from_cell(row.get_ref(at).map_err(failed)?, *kind);
            let _ = write!(out, "{comma}{name}:{value}");
        }
        out.push('}');
    }
    out.push(']');
    Ok(out)
}

fn from_cell(cell: ValueRef<'_>, kind: Kind) -> Value {
    const EXACT: u64 = (1 << 53) - 1;
    let bytes = |bytes: &[u8]| json!({ "$bytes": BASE64_STANDARD.encode(bytes) });
    match cell {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) if kind == Kind::Bool => json!(n != 0),
        ValueRef::Integer(n) if n.unsigned_abs() <= EXACT => json!(n),
        ValueRef::Integer(n) => json!(n.to_string()),
        // Null for an infinity, which JSON has no word for.
        ValueRef::Real(n) => json!(n),
        ValueRef::Text(text) if kind == Kind::Blob => bytes(text),
        ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
        ValueRef::Blob(blob) => bytes(blob),
    }
}

/// A statement's parameters, which cross as the text of a JSON array.
fn parameters(json: Option<&Value>) -> Result<Vec<Cell>, Failure> {
    let text = json.and_then(Value::as_str).unwrap_or("[]");
    let params: Vec<Value> = serde_json::from_str(text)
        .map_err(|error| failure(format!("E_ATLAS_INTERNAL: Invalid params JSON: {error}")))?;
    Ok(cells(&params))
}

fn cells(params: &[Value]) -> Vec<Cell> {
    params.iter().map(to_cell).collect()
}

/// atlas's envelopes: `$bigint`, `$bytes`, and `$json` around a document that
/// has the look of one. Any other object is a JSON document, kept as text.
fn to_cell(value: &Value) -> Cell {
    match value {
        Value::Null => Cell::Null,
        Value::Bool(yes) => Cell::Integer(i64::from(*yes)),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(n), _) => Cell::Integer(n),
            (None, Some(n)) => Cell::Real(n),
            (None, None) => Cell::Text(n.to_string()),
        },
        Value::String(text) => Cell::Text(text.clone()),
        Value::Object(map) if map.len() == 1 => {
            if let Some(document) = map.get("$json") {
                return Cell::Text(document.to_string());
            }
            if let Some(Value::String(digits)) = map.get("$bigint") {
                return digits
                    .parse()
                    .map_or_else(|_| Cell::Text(digits.clone()), Cell::Integer);
            }
            if let Some(Value::String(base64)) = map.get("$bytes") {
                if let Ok(bytes) = BASE64_STANDARD.decode(base64) {
                    return Cell::Blob(bytes);
                }
            }
            Cell::Text(value.to_string())
        }
        _ => Cell::Text(value.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(atlas: &Atlas, name: &str, args: Value) -> Answer {
        let (tell, told) = std::sync::mpsc::channel();
        let method = METHODS.iter().position(|known| *known == name).unwrap();
        let settle = Box::new(move |answer| tell.send(answer).unwrap());
        atlas.start(method, args.as_array().unwrap().clone(), settle);
        told.recv().unwrap()
    }

    fn rows(atlas: &Atlas, handle: &Value, sql: &str, params: &Value) -> Value {
        let found = ask(atlas, "query", json!([handle, sql, params.to_string()])).unwrap();
        serde_json::from_str(found.as_str().unwrap()).unwrap()
    }

    fn run(atlas: &Atlas, handle: &Value, sql: &str) -> Answer {
        ask(atlas, "execute", json!([handle, sql, "[]"]))
    }

    fn memory(atlas: &Atlas) -> Value {
        ask(atlas, "connect", json!(["sqlite::memory:", []])).unwrap()
    }

    #[test]
    fn values_come_back_by_their_column_s_type() {
        let atlas = Atlas::default();
        let db = memory(&atlas);
        run(
            &atlas,
            &db,
            "CREATE TABLE t (id INTEGER PRIMARY KEY, done BOOLEAN, size BIGINT, data BLOB, doc TEXT, n REAL)",
        )
        .unwrap();
        let insert = "INSERT INTO t (done, size, data, doc, n) VALUES (?, ?, ?, ?, ?)";
        let params = json!([true, { "$bigint": "9223372036854775807" }, { "$bytes": "AP8=" }, { "$json": { "$bytes": "x" } }, 2]);
        let done = ask(&atlas, "execute", json!([db, insert, params.to_string()])).unwrap();
        let done: Value = serde_json::from_str(done.as_str().unwrap()).unwrap();
        assert_eq!(done, json!({ "rows_affected": 1, "last_insert_id": 1 }));
        assert_eq!(
            rows(
                &atlas,
                &db,
                "SELECT *, count(*) AS \"a\"\"b\" FROM t",
                &json!([])
            ),
            json!([{
                "id": 1, "done": true, "size": "9223372036854775807",
                "data": { "$bytes": "AP8=" }, "doc": "{\"$bytes\":\"x\"}", "n": 2.0, "a\"b": 1
            }])
        );
        assert_eq!(
            rows(&atlas, &db, "SELECT done FROM t WHERE id = ?", &json!([9])),
            json!([])
        );
    }

    #[test]
    fn an_error_has_atlas_s_code_and_sqlite_s() {
        let atlas = Atlas::default();
        let db = memory(&atlas);
        // Several statements without parameters, as a migration's raw SQL.
        run(
            &atlas,
            &db,
            "CREATE TABLE t (a UNIQUE); INSERT INTO t VALUES (1);",
        )
        .unwrap();
        let start = |answer: Answer, with: &str| {
            let message = answer.unwrap_err().message;
            assert!(message.starts_with(with), "{message}");
        };
        start(
            run(&atlas, &db, "INSERT INTO t VALUES (1)"),
            "E_ATLAS_QUERY_FAILED: [2067] Execute failed: ",
        );
        start(
            ask(&atlas, "query", json!([db, "SELEC 1", "[]"])),
            "E_ATLAS_QUERY_FAILED: [1] Query failed: ",
        );
        start(
            ask(&atlas, "query", json!([db, "SELECT ?", "[]"])),
            "E_ATLAS_INVALID_BINDING: ",
        );
        for (url, pragmas, code) in [
            ("postgres://x", json!([]), "E_UNSUPPORTED_CLIENT: "),
            (
                "sqlite:../x",
                json!([]),
                "E_ATLAS_INVALID_CONNECTION_CONFIG: ",
            ),
            (
                "sqlite::memory:",
                json!([["a;b", "1"]]),
                "E_ATLAS_INVALID_PRAGMA: ",
            ),
        ] {
            start(ask(&atlas, "connect", json!([url, pragmas])), code);
        }
        start(
            ask(&atlas, "begin", json!([db, "snapshot"])),
            "E_ATLAS_INVALID_ISOLATION_LEVEL: ",
        );
    }

    #[test]
    fn a_transaction_is_kept_or_undone() {
        let atlas = Atlas::default();
        let db = memory(&atlas);
        run(&atlas, &db, "CREATE TABLE t (a)").unwrap();
        let count = |handle: &Value| {
            rows(&atlas, handle, "SELECT count(*) AS n FROM t", &json!([]))[0]["n"].clone()
        };
        for (how, kept) in [("rollback", 0), ("commit", 1)] {
            let trx = ask(&atlas, "begin", json!([db, null])).unwrap();
            run(&atlas, &trx, "INSERT INTO t VALUES (1)").unwrap();
            assert_eq!(count(&trx), 1);
            ask(&atlas, how, json!([trx])).unwrap();
            assert_eq!(count(&db), kept);
            for name in [how, "query"] {
                let late = ask(&atlas, name, json!([trx, "SELECT 1", "[]"])).unwrap_err();
                assert!(late.message.starts_with("E_ATLAS_TRANSACTION_FINISHED"));
            }
        }
    }

    #[test]
    fn a_refused_commit_leaves_nothing_open() {
        let atlas = Atlas::default();
        let db = memory(&atlas);
        run(
            &atlas,
            &db,
            "CREATE TABLE a (id INTEGER PRIMARY KEY);
             CREATE TABLE b (a REFERENCES a (id) DEFERRABLE INITIALLY DEFERRED)",
        )
        .unwrap();
        let trx = ask(&atlas, "begin", json!([db, null])).unwrap();
        run(&atlas, &trx, "INSERT INTO b VALUES (7)").unwrap();
        let refused = ask(&atlas, "commit", json!([trx])).unwrap_err();
        assert!(refused.message.contains("[787] COMMIT failed"), "{refused}");
        assert_eq!(rows(&atlas, &db, "SELECT * FROM b", &json!([])), json!([]));
        let next = ask(&atlas, "begin", json!([db, null])).unwrap();
        assert!(ask(&atlas, "commit", json!([next])).is_ok());
    }

    #[test]
    fn a_batch_is_all_or_nothing_and_a_closed_database_stays_so() {
        let atlas = Atlas::default();
        let db = memory(&atlas);
        run(&atlas, &db, "CREATE TABLE t (a UNIQUE)").unwrap();
        let batch = |values: &[i32]| {
            let insert = |a: &i32| json!(["INSERT INTO t VALUES (?)", [a]]);
            let all: Vec<_> = values.iter().map(insert).collect();
            ask(&atlas, "batch", json!([db, json!(all).to_string()]))
        };
        assert_eq!(batch(&[1, 2]), Ok(json!(2)));
        assert!(batch(&[3, 1]).is_err());
        assert_eq!(
            rows(&atlas, &db, "SELECT a FROM t", &json!([])),
            json!([{ "a": 1 }, { "a": 2 }])
        );
        let trx = ask(&atlas, "begin", json!([db, null])).unwrap();
        for _ in 0..2 {
            assert_eq!(ask(&atlas, "close", json!([db])), Ok(Value::Null));
        }
        for (handle, says) in [(db, "database is closed"), (trx, "already finished")] {
            let late = run(&atlas, &handle, "SELECT 1").unwrap_err();
            assert!(late.message.contains(says), "{late}");
        }
        assert!(lock(&atlas.open).handles.is_empty());
    }
}
