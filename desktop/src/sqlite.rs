//! `OrbitSqlite`: the app's local databases (js/sqlite.ts). Each open one has
//! a thread of its own, which runs its statements in order.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::prelude::{Engine, BASE64_STANDARD};
use rusqlite::types::{Value as Cell, ValueRef};
use rusqlite::{params_from_iter, Connection, ErrorCode, Params, Statement, TransactionBehavior};
use serde_json::{json, Map, Value};

use crate::folders;
use crate::modules::{no_method, Answer, Failure, Module, Settle};
use crate::worker::Worker;

struct Database {
    worker: Worker,
    connection: Arc<Mutex<Option<Connection>>>,
}

#[derive(Default)]
pub struct Sqlite {
    /// The last id given, and the open ones by theirs.
    open: Arc<Mutex<(u64, HashMap<u64, Database>)>>,
}

const METHODS: [&str; 5] = ["open", "query", "execute", "batch", "close"];

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn failure(message: impl Into<String>) -> Failure {
    Failure::new("E_ORBIT_SQLITE_FAILED", message)
}

/// How long a connection waits for another to be done writing.
const PATIENCE: Duration = Duration::from_secs(5);

fn failed(error: rusqlite::Error) -> Failure {
    let code = match error.sqlite_error_code() {
        Some(ErrorCode::ConstraintViolation) => "E_ORBIT_SQLITE_CONSTRAINT",
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "E_ORBIT_SQLITE_BUSY",
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => "E_ORBIT_SQLITE_CORRUPT",
        _ => "E_ORBIT_SQLITE_FAILED",
    };
    Failure::new(code, error.to_string())
}

impl Module for Sqlite {
    fn promises(&self) -> &'static [&'static str] {
        &METHODS
    }

    fn start(&self, method: usize, args: Vec<Value>, settle: Settle) {
        let method = METHODS.get(method).copied().unwrap_or("");
        let mut open = lock(&self.open);
        if method == "open" {
            let worker = match Worker::new("orbit-sqlite") {
                Ok(worker) => worker,
                Err(error) => return settle(Err(failure(error.to_string()))),
            };
            open.0 += 1;
            let id = open.0;
            let connection = Arc::new(Mutex::new(None));
            let made = Arc::clone(&connection);
            let all = Arc::clone(&self.open);
            worker.run(
                move || match open_at(&args) {
                    Ok(connection) => {
                        *lock(&made) = Some(connection);
                        Ok(json!(id))
                    }
                    Err(failure) => {
                        lock(&all).1.remove(&id);
                        Err(failure)
                    }
                },
                settle,
            );
            open.1.insert(id, Database { worker, connection });
            return;
        }
        let id = args.first().and_then(Value::as_u64).unwrap_or(0);
        let Some(database) = open.1.get(&id) else {
            return settle(Err(closed()));
        };
        let connection = Arc::clone(&database.connection);
        database.worker.run(
            move || {
                let mut connection = lock(&connection);
                if method == "close" {
                    // Its last statements ran: this one came after.
                    return match connection.take().map(Connection::close) {
                        Some(Err((_, error))) => Err(failed(error)),
                        _ => Ok(Value::Null),
                    };
                }
                run(connection.as_mut().ok_or_else(closed)?, method, &args[1..])
            },
            settle,
        );
        if method == "close" {
            open.1.remove(&id);
        }
    }
}

fn closed() -> Failure {
    Failure::new("E_ORBIT_SQLITE_CLOSED", "the database is closed")
}

/// `[name, migrations]`.
fn open_at(args: &[Value]) -> Result<Connection, Failure> {
    let name = args.first().and_then(Value::as_str).unwrap_or("");
    let mut connection = if name == ":memory:" {
        Connection::open_in_memory().map_err(failed)?
    } else {
        if !folders::is_name(name) {
            return Err(failure(format!("{name:?} is not a file's name")));
        }
        let folder = folders::data("databases")?;
        folders::make(&folder).map_err(|error| failure(error.to_string()))?;
        Connection::open(folder.join(name)).map_err(failed)?
    };
    prepare(&mut connection, args.get(1))?;
    Ok(connection)
}

/// The one statement SQLite refuses at once, whatever the busy timeout, while
/// another connection makes the same change to a new file.
fn to_wal(connection: &Connection) -> Result<(), Failure> {
    let until = Instant::now() + PATIENCE;
    loop {
        match connection.execute_batch("PRAGMA journal_mode = WAL") {
            Err(error)
                if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy)
                    && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            done => return done.map_err(failed),
        }
    }
}

/// What every connection of an app starts with.
pub fn settings(connection: &Connection) -> Result<(), Failure> {
    // Another window of the app may be writing.
    connection.busy_timeout(PATIENCE).map_err(failed)?;
    // atlas's SQLITE_PROD_PRAGMAS, and the foreign keys SQLite leaves off.
    to_wal(connection)?;
    connection
        .execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")
        .map_err(failed)
}

fn prepare(connection: &mut Connection, migrations: Option<&Value>) -> Result<(), Failure> {
    settings(connection)?;
    let none = Vec::new();
    let migrations = migrations.and_then(Value::as_array).unwrap_or(&none);
    if migrations.is_empty() {
        return Ok(());
    }
    // All of them or none, the version read under the write lock: two windows
    // opened together migrate once.
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(failed)?;
    let version: i64 = transaction
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(failed)?;
    let done = usize::try_from(version).unwrap_or(0);
    if done > migrations.len() {
        return Err(Failure::new(
            "E_ORBIT_SQLITE_NEWER",
            format!(
                "the database is at version {done}, this app knows {}: a newer one wrote it",
                migrations.len()
            ),
        ));
    }
    for (at, migration) in migrations.iter().enumerate().skip(done) {
        transaction
            .execute_batch(migration.as_str().unwrap_or(""))
            .map_err(|error| {
                let failed = failed(error);
                Failure::new(
                    failed.code,
                    format!("migration {}: {}", at + 1, failed.message),
                )
            })?;
    }
    transaction
        .execute_batch(&format!("PRAGMA user_version = {}", migrations.len()))
        .map_err(failed)?;
    transaction.commit().map_err(failed)
}

fn run(connection: &mut Connection, method: &str, args: &[Value]) -> Answer {
    let sql = args.first().and_then(Value::as_str).unwrap_or("");
    match method {
        "query" => query(connection, sql, args.get(1)),
        "execute" => {
            let changed = execute(connection, sql, args.get(1))?;
            Ok(json!({ "rowsAffected": changed, "lastInsertId": connection.last_insert_rowid() }))
        }
        "batch" => {
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(failed)?;
            let mut changed = 0;
            for statement in args.first().and_then(Value::as_array).into_iter().flatten() {
                let sql = statement["sql"].as_str().unwrap_or("");
                changed += execute(&transaction, sql, statement.get("params"))?;
            }
            transaction.commit().map_err(failed)?;
            Ok(json!(changed))
        }
        _ => Err(no_method()),
    }
}

/// How many rows it changed, those of its triggers left out.
fn execute(connection: &Connection, sql: &str, params: Option<&Value>) -> Result<u64, Failure> {
    let mut statement = connection.prepare_cached(sql).map_err(failed)?;
    finish(connection, &mut statement, params_from_iter(cells(params)?)).map_err(failed)
}

/// Run a statement to its end: it may give rows back (RETURNING, a pragma).
pub fn finish(
    connection: &Connection,
    statement: &mut Statement<'_>,
    params: impl Params,
) -> rusqlite::Result<u64> {
    let before = connection.total_changes();
    let mut rows = statement.query(params)?;
    while rows.next()?.is_some() {}
    // `changes` is the last writing statement's, which may be an earlier one.
    Ok(if connection.total_changes() == before {
        0
    } else {
        connection.changes()
    })
}

fn query(connection: &Connection, sql: &str, params: Option<&Value>) -> Answer {
    let mut statement = connection.prepare_cached(sql).map_err(failed)?;
    let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
    let mut rows = statement
        .query(params_from_iter(cells(params)?))
        .map_err(failed)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next().map_err(failed)? {
        let mut cells = Vec::with_capacity(columns.len());
        for at in 0..columns.len() {
            cells.push(from_cell(row.get_ref(at).map_err(failed)?));
        }
        found.push(Value::Array(cells));
    }
    Ok(json!({ "columns": columns, "rows": found }))
}

/// What JSON has no word for crosses as an object of one key: `int` (an
/// integer JS's numbers cannot hold), `real` (an infinity), `base64`.
fn from_cell(cell: ValueRef<'_>) -> Value {
    const EXACT: u64 = (1 << 53) - 1;
    let one = |key: &str, text: String| {
        Value::Object(Map::from_iter([(key.to_owned(), Value::String(text))]))
    };
    match cell {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) if n.unsigned_abs() <= EXACT => json!(n),
        ValueRef::Integer(n) => one("int", n.to_string()),
        ValueRef::Real(n) if n.is_finite() => json!(n),
        ValueRef::Real(n) => one(
            "real",
            if n > 0.0 { "Infinity" } else { "-Infinity" }.to_owned(),
        ),
        ValueRef::Text(text) => Value::String(String::from_utf8_lossy(text).into_owned()),
        ValueRef::Blob(bytes) => one("base64", BASE64_STANDARD.encode(bytes)),
    }
}

fn cells(params: Option<&Value>) -> Result<Vec<Cell>, Failure> {
    let none = Vec::new();
    let params = params.and_then(Value::as_array).unwrap_or(&none);
    params.iter().map(to_cell).collect()
}

fn to_cell(value: &Value) -> Result<Cell, Failure> {
    let bad = || failure(format!("a parameter SQLite has no type for: {value}"));
    let part = |key: &str| value[key].as_str();
    match value {
        Value::Null => Ok(Cell::Null),
        Value::Bool(yes) => Ok(Cell::Integer(i64::from(*yes))),
        Value::Number(n) => n
            .as_i64()
            .map(Cell::Integer)
            .or_else(|| n.as_f64().map(Cell::Real))
            .ok_or_else(bad),
        Value::String(text) => Ok(Cell::Text(text.clone())),
        Value::Object(_) => {
            if let Some(int) = part("int") {
                int.parse().map(Cell::Integer).map_err(|_| bad())
            } else if let Some(real) = part("real") {
                real.parse().map(Cell::Real).map_err(|_| bad())
            } else {
                part("base64")
                    .and_then(|base64| BASE64_STANDARD.decode(base64).ok())
                    .map(Cell::Blob)
                    .ok_or_else(bad)
            }
        }
        Value::Array(_) => Err(bad()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(migrations: Value) -> Result<Connection, Failure> {
        open_at(&[json!(":memory:"), migrations])
    }

    fn ask(connection: &mut Connection, method: &str, args: Value) -> Answer {
        run(connection, method, args.as_array().unwrap())
    }

    #[test]
    fn a_database_that_does_not_open_is_forgotten() {
        let sqlite = Sqlite::default();
        let ask = |method: usize, args: Value| {
            let (tell, told) = std::sync::mpsc::channel();
            let settle = Box::new(move |answer| tell.send(answer).unwrap());
            sqlite.start(method, args.as_array().unwrap().clone(), settle);
            told.recv().unwrap()
        };
        assert!(ask(0, json!([":memory:", ["nonsense"]])).is_err());
        assert!(ask(0, json!(["../out.db", []])).is_err());
        assert!(lock(&sqlite.open).1.is_empty());
        let id = ask(0, json!([":memory:", []])).unwrap();
        assert!(ask(1, json!([id, "SELECT 1"])).is_ok());
        assert_eq!(ask(4, json!([id])), Ok(Value::Null));
        let late = ask(1, json!([id, "SELECT 1"])).unwrap_err();
        assert_eq!(late.code, "E_ORBIT_SQLITE_CLOSED");
    }

    #[test]
    fn every_value_comes_back_as_it_went() {
        let mut db = memory(json!([])).unwrap();
        let values = json!([
            null, 1, -1.5, "é😀\u{0}x", 9_007_199_254_740_991_i64,
            { "int": "9223372036854775807" }, { "int": "-9223372036854775808" },
            { "real": "Infinity" }, { "real": "-Infinity" }, { "base64": "AP8=" }, { "base64": "" }
        ]);
        let found = ask(
            &mut db,
            "query",
            json!(["SELECT ?,?,?,?,?,?,?,?,?,?,?", values]),
        )
        .unwrap();
        assert_eq!(found["rows"][0], values);
        let kinds = json!(["SELECT typeof(?), typeof(?), typeof(?)", [true, 2.5, 3]]);
        let found = ask(&mut db, "query", kinds).unwrap();
        assert_eq!(found["rows"][0], json!(["integer", "real", "integer"]));
        for bad in [
            json!([]),
            json!({ "int": "9223372036854775808" }),
            json!({ "x": "" }),
        ] {
            assert!(ask(&mut db, "query", json!(["SELECT ?", [bad]])).is_err());
        }
    }

    #[test]
    fn counts_the_rows_a_statement_changed() {
        let mut db = memory(json!(["CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT)"])).unwrap();
        let insert = "INSERT INTO t (a) VALUES (?), (?) RETURNING id";
        let done = ask(&mut db, "execute", json!([insert, ["x", "y"]])).unwrap();
        assert_eq!(done, json!({ "rowsAffected": 2, "lastInsertId": 2 }));
        for sql in [
            "CREATE TABLE u (a)",
            "DELETE FROM t WHERE id = 9",
            "SELECT * FROM t",
        ] {
            assert_eq!(
                ask(&mut db, "execute", json!([sql])).unwrap()["rowsAffected"],
                0,
                "{sql}"
            );
        }
    }

    #[test]
    fn refuses_two_statements_and_a_wrong_count_of_parameters() {
        let mut db = memory(json!([])).unwrap();
        for args in [
            json!(["SELECT 1; SELECT 2"]),
            json!(["SELECT ?", []]),
            json!(["SELECT 1", [1]]),
        ] {
            assert!(ask(&mut db, "query", args.clone()).is_err(), "{args}");
        }
    }

    #[test]
    fn a_batch_is_all_or_nothing() {
        let mut db = memory(json!(["CREATE TABLE t (a UNIQUE)"])).unwrap();
        let insert = |a: i32| json!({ "sql": "INSERT INTO t VALUES (?)", "params": [a] });
        assert_eq!(
            ask(&mut db, "batch", json!([[insert(1), insert(2)]])),
            Ok(json!(2))
        );
        let failed = ask(&mut db, "batch", json!([[insert(3), insert(1)]])).unwrap_err();
        assert_eq!(failed.code, "E_ORBIT_SQLITE_CONSTRAINT");
        let count = ask(&mut db, "query", json!(["SELECT count(*) FROM t"])).unwrap();
        assert_eq!(count["rows"][0][0], 2);
    }

    #[test]
    fn migrates_once_all_or_nothing_and_never_back() {
        let mut db = memory(json!(["CREATE TABLE a (x)"])).unwrap();
        let two = json!(["not run again", "CREATE TABLE b (x); CREATE TABLE c (x)"]);
        prepare(&mut db, Some(&two)).unwrap();
        prepare(&mut db, Some(&two)).unwrap();
        let bad = json!(["", "", "CREATE TABLE d (x)", "nonsense"]);
        assert!(prepare(&mut db, Some(&bad))
            .unwrap_err()
            .message
            .starts_with("migration 4"));
        assert!(ask(&mut db, "query", json!(["SELECT * FROM c"])).is_ok());
        assert!(ask(&mut db, "query", json!(["SELECT * FROM d"])).is_err());
        let older = prepare(&mut db, Some(&json!(["x"]))).unwrap_err();
        assert_eq!(older.code, "E_ORBIT_SQLITE_NEWER");
    }

    #[test]
    fn connections_opened_together_on_a_new_file_wait_their_turn() {
        let folder = std::env::temp_dir().join(format!("orbit-sqlite-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for round in 0..60 {
            let file = folder.join(format!("{round}.db"));
            let start = std::sync::Barrier::new(6);
            std::thread::scope(|scope| {
                for _ in 0..6 {
                    scope.spawn(|| {
                        start.wait();
                        let mut connection = Connection::open(&file).unwrap();
                        prepare(&mut connection, Some(&json!(["CREATE TABLE t (n)"])))
                            .unwrap_or_else(|failure| panic!("{failure}"));
                    });
                }
            });
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
