//! `ChronosEngine` and `AtlasQuery`: the Rust engines of @c9up/chronos and
//! @c9up/atlas, which Node loads as binaries. The same calls with the same
//! answers as their `-napi` crates, which the packages' own code reads.

use std::panic::{catch_unwind, AssertUnwindSafe};

use atlas_query::Dialect;
use chronos_engine as chronos;
use serde_json::{json, Value};

use crate::modules::Module;

struct Args<'a>(&'a [Value]);

impl<'a> Args<'a> {
    fn maybe(&self, at: usize) -> Option<&'a str> {
        self.0.get(at).and_then(Value::as_str)
    }
    fn text(&self, at: usize) -> &'a str {
        self.maybe(at).unwrap_or("")
    }
    /// As napi reads a JS number into an integer: without its fraction.
    #[allow(clippy::cast_possible_truncation)]
    fn int(&self, at: usize) -> i64 {
        let number = self.0.get(at);
        number
            .and_then(Value::as_i64)
            .or_else(|| number.and_then(Value::as_f64).map(|n| n as i64))
            .unwrap_or(0)
    }
    fn year(&self, at: usize) -> i32 {
        i32::try_from(self.int(at)).unwrap_or(i32::MAX)
    }
}

type Method = (&'static str, fn(&Args) -> Result<Value, String>);

/// A call that panics is an error of the app's, not its end.
fn answer(methods: &[Method], method: usize, args: &[Value], panic: &str) -> Result<Value, String> {
    let (_, run) = methods.get(method).ok_or("no such method")?;
    catch_unwind(AssertUnwindSafe(|| run(&Args(args)))).unwrap_or_else(|_| Err(panic.to_owned()))
}

const fn names<const N: usize>(methods: &[Method; N]) -> [&'static str; N] {
    let mut names = [""; N];
    let mut at = 0;
    while at < N {
        names[at] = methods[at].0;
        at += 1;
    }
    names
}

const CHRONOS: [Method; 21] = [
    ("add", |a| {
        chronos::add(a.text(0), a.int(1), a.text(2)).map(Value::from)
    }),
    ("diff", |a| {
        chronos::diff(a.text(0), a.text(1), a.text(2)).map(Value::from)
    }),
    ("startOf", |a| {
        chronos::start_of(a.text(0), a.text(1)).map(Value::from)
    }),
    ("endOf", |a| {
        chronos::end_of(a.text(0), a.text(1)).map(Value::from)
    }),
    ("format", |a| {
        chronos::format(a.text(0), a.text(1)).map(Value::from)
    }),
    ("calendarParts", |a| {
        let parts = chronos::calendar_parts(a.text(0))?;
        Ok(json!({
            "year": parts.year,
            "month": parts.month,
            "day": parts.day,
            "hour": parts.hour,
            "minute": parts.minute,
            "second": parts.second,
            "millisecond": parts.millisecond,
            "weekday": parts.weekday,
            "weekNumber": parts.week_number,
            "weekYear": parts.week_year,
            "ordinal": parts.ordinal,
            "quarter": parts.quarter,
            "daysInMonth": parts.days_in_month,
            "daysInYear": parts.days_in_year,
            "isLeapYear": parts.is_leap_year,
        }))
    }),
    ("validateTimezone", |a| {
        chronos::validate_timezone(a.text(0)).map(Value::from)
    }),
    ("toZone", |a| {
        let zoned = chronos::to_zone(a.text(0), a.text(1))?;
        Ok(json!({
            "iso": zoned.iso,
            "offsetMinutes": zoned.offset_minutes,
            "zoneName": zoned.zone_name,
        }))
    }),
    ("addInZone", |a| {
        chronos::add_in_zone(a.text(0), a.int(1), a.text(2), a.text(3)).map(Value::from)
    }),
    ("startOfInZone", |a| {
        chronos::start_of_in_zone(a.text(0), a.text(1), a.text(2)).map(Value::from)
    }),
    ("endOfInZone", |a| {
        chronos::end_of_in_zone(a.text(0), a.text(1), a.text(2)).map(Value::from)
    }),
    ("diffInZone", |a| {
        chronos::diff_in_zone(a.text(0), a.text(1), a.text(2), a.text(3)).map(Value::from)
    }),
    ("zoneOffset", |a| {
        chronos::zone_offset(a.text(0), a.text(1)).map(Value::from)
    }),
    ("fromLocal", |a| {
        chronos::from_local(a.text(0), a.text(1)).map(Value::from)
    }),
    ("parseRfc2822", |a| {
        chronos::parse_rfc2822(a.text(0)).map(Value::from)
    }),
    ("parseSql", |a| {
        chronos::parse_sql(a.text(0), a.maybe(1)).map(Value::from)
    }),
    ("parseHttp", |a| {
        chronos::parse_http(a.text(0)).map(Value::from)
    }),
    ("rruleExpand", |a| {
        let limit = usize::try_from(a.int(2)).unwrap_or(0);
        chronos::rrule_expand(a.maybe(0), a.text(1), limit, a.maybe(3)).map(Value::from)
    }),
    ("easterDate", |a| {
        chronos::holidays::easter_date(a.year(0)).map(|date| Value::from(date.to_string()))
    }),
    ("holidays", |a| {
        let days = chronos::holidays::holidays(a.year(0), a.text(1), a.maybe(2))?;
        Ok(days
            .into_iter()
            .map(|day| json!({ "date": day.date.to_string(), "key": day.key.to_string() }))
            .collect())
    }),
    ("isHoliday", |a| {
        chronos::holidays::is_holiday(a.text(0), a.text(1), a.maybe(2)).map(Value::from)
    }),
];

pub struct Chronos;

impl Module for Chronos {
    fn methods(&self) -> &'static [&'static str] {
        const NAMES: [&str; CHRONOS.len()] = names(&CHRONOS);
        &NAMES
    }
    fn call(&self, method: usize, args: &[Value]) -> Result<Value, String> {
        answer(&CHRONOS, method, args, "Internal panic in chronos engine")
    }
}

const COMPILER: [Method; 3] = [
    ("compileStatement", |a| {
        let dialect = Dialect::from_name(a.text(1))?;
        let spec: atlas_query::StatementSpec = serde_json::from_str(a.text(0))
            .map_err(|error| format!("E_ATLAS_INVALID_SPEC: invalid statement spec: {error}"))?;
        let compiled = atlas_query::compile_statement(&spec, dialect)?;
        serde_json::to_string(&compiled)
            .map(Value::from)
            .map_err(|error| {
                format!("E_ATLAS_INTERNAL: could not serialize the compiled statement: {error}")
            })
    }),
    ("namedToPositional", |a| {
        let dialect = Dialect::from_name(a.text(2))?;
        let keys = a.0.get(1).and_then(Value::as_array);
        let known = |name: &str| keys.is_some_and(|keys| keys.iter().any(|key| key == name));
        let made = atlas_query::named_to_positional(a.text(0), known, dialect)?;
        Ok(json!({ "sql": made.sql, "names": made.names }))
    }),
    ("checkArithmeticTail", |a| {
        let tail = a.text(0);
        atlas_query::check_arithmetic_tail(tail)
            .map(|()| Value::Null)
            .map_err(|reason| {
                format!("E_ATLAS_INVALID_EXPRESSION: whereExpr: extraExpression '{tail}' {reason}. Use whereRaw() for anything else.")
            })
    }),
];

pub struct Compiler;

impl Module for Compiler {
    fn methods(&self) -> &'static [&'static str] {
        const NAMES: [&str; COMPILER.len()] = names(&COMPILER);
        &NAMES
    }
    fn call(&self, method: usize, args: &[Value]) -> Result<Value, String> {
        let panic = "E_ATLAS_INTERNAL: internal panic in statement compiler";
        answer(&COMPILER, method, args, panic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(module: &dyn Module, name: &str, args: Value) -> Result<Value, String> {
        let method = module.methods().iter().position(|known| *known == name);
        module.call(method.unwrap(), args.as_array().unwrap())
    }

    #[test]
    fn chronos_answers_as_on_node() {
        let ask = |name, args| ask(&Chronos, name, args);
        let noon = "2026-03-28T12:00:00.000Z";
        assert_eq!(
            ask("addInZone", json!([noon, 1, "day", "Europe/Zurich"])),
            Ok(json!("2026-03-29T11:00:00.000Z"))
        );
        assert_eq!(
            ask("zoneOffset", json!([noon, "Europe/Zurich"])),
            Ok(json!(60))
        );
        assert_eq!(
            ask("calendarParts", json!([noon])).unwrap()["daysInMonth"],
            31
        );
        assert_eq!(ask("easterDate", json!([2026])), Ok(json!("2026-04-05")));
        assert_eq!(
            ask("isHoliday", json!(["2026-08-01", "CH", null])),
            Ok(json!(true))
        );
        let days = json!([noon, "FREQ=DAILY;COUNT=3", 10, null]);
        assert_eq!(
            ask("rruleExpand", days).unwrap().as_array().unwrap().len(),
            3
        );
        assert!(ask("toZone", json!([noon, "Mars/Base"]))
            .unwrap_err()
            .contains("timezone"));
    }

    #[test]
    fn atlas_compiles_as_on_node() {
        let ask = |name, args| ask(&Compiler, name, args);
        let drop = json!({ "kind": "dropTable", "table": "notes", "ifExists": true }).to_string();
        let compiled = ask("compileStatement", json!([drop, "sqlite"])).unwrap();
        assert!(compiled
            .as_str()
            .unwrap()
            .contains("DROP TABLE IF EXISTS \\\"notes\\\""));
        assert!(ask("compileStatement", json!(["{}", "sqlite"]))
            .unwrap_err()
            .starts_with("E_ATLAS_INVALID_SPEC: "));
        assert_eq!(
            ask(
                "namedToPositional",
                json!(["a = :a AND b = ':a'", ["a"], "sqlite"])
            ),
            Ok(json!({ "sql": "a = ? AND b = ':a'", "names": ["a"] }))
        );
        assert_eq!(ask("checkArithmeticTail", json!(["+ 1"])), Ok(Value::Null));
        assert!(ask("checkArithmeticTail", json!(["; DROP TABLE t"]))
            .unwrap_err()
            .starts_with("E_ATLAS_INVALID_EXPRESSION: "));
    }
}
