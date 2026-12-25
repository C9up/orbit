//! `AtlasQuery`, the compiler of atlas's statements.

use atlas_query::Dialect;
use serde_json::{json, Value};

use super::{answer, names, Method};
use crate::modules::Module;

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
    use super::super::tests::ask;
    use super::*;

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
