//! Tests de aceptación de prepared statements en WASI/WASM (SPEC-0215).
//!
//! Se ejecutan en host con el mismo motor que corre en `wasm32-wasip1`; el
//! smoke test WASI real vive en `examples/wasi_smoke.rs`.

#![cfg(feature = "engine")]
#![allow(clippy::expect_used)]

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, ParamValue, ScalarValue};
use ruscadb_wasm::WasmSession;
use serde_json::Value;

fn open_session(tag: &str, max_prepared: usize) -> (tempfile::TempDir, WasmSession) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join(format!("{tag}.data"));
    let mut session = WasmSession::open(&path, 64, max_prepared).expect("session");
    session
        .database_mut()
        .create_table(
            "t",
            vec![
                ColumnDef {
                    name: "id".to_string(),
                    col_type: ColumnType::Int,
                },
                ColumnDef {
                    name: "name".to_string(),
                    col_type: ColumnType::Text,
                },
            ],
        )
        .expect("create");
    (dir, session)
}

fn insert_row(session: &mut WasmSession, id: i64, name: &str) {
    let info = session
        .prepare("INSERT INTO t (id, name) VALUES ($1, $2)")
        .expect("prepare insert");
    session
        .execute(
            info.id,
            &[ParamValue::Int(id), ParamValue::Text(name.to_string())],
        )
        .expect("insert");
}

#[test] // @spec AC-0215-01
fn test_ac_0215_01_wasm_prepared_roundtrip() {
    let (_dir, mut session) = open_session("roundtrip", 8);
    insert_row(&mut session, 42, "wasm");
    let info = session
        .prepare("SELECT * FROM t WHERE id = $1")
        .expect("prepare select");
    assert_eq!(info.param_count, 1);
    assert!(info.ast_reused);
    let rows = session
        .execute(info.id, &[ParamValue::Int(42)])
        .expect("select");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].get("name"),
        Some(&ScalarValue::Text("wasm".to_string()))
    );

    let json: Value = serde_json::from_str(&session.execute_json(info.id, "[42]")).expect("json");
    assert_eq!(json["ok"], Value::Bool(true));
    assert_eq!(json["row_count"], Value::from(1));
    assert_eq!(json["rows"][0]["name"], Value::String("wasm".to_string()));
}

#[test] // @spec AC-0215-02
fn test_ac_0215_02_wasm_prepared_errors() {
    let (_dir, mut session) = open_session("errors", 8);
    let unknown = session.execute(999, &[]).expect_err("id desconocido");
    assert!(unknown.to_string().contains("no existe"));

    let info = session
        .prepare("SELECT * FROM t WHERE id = $1")
        .expect("prepare");
    let arity = session
        .execute(info.id, &[])
        .expect_err("aridad incorrecta");
    assert!(!arity.to_string().is_empty());

    let bad_json: Value =
        serde_json::from_str(&session.execute_json(info.id, "{no-json")).expect("json");
    assert_eq!(bad_json["ok"], Value::Bool(false));
    assert_eq!(
        bad_json["error"]["code"],
        Value::String("params".to_string())
    );

    let wrong_type: Value =
        serde_json::from_str(&session.execute_json(info.id, "[{\"type\":\"bogus\",\"value\":1}]"))
            .expect("json");
    assert_eq!(wrong_type["ok"], Value::Bool(false));
    assert!(!session.prepare("SELECT * FROM t WHERE id = $2").is_ok());
}

#[test] // @spec AC-0215-03
fn test_ac_0215_03_wasm_prepared_lru() {
    let (_dir, mut session) = open_session("lru", 2);
    let first = session.prepare("SELECT * FROM t WHERE id = $1").expect("1");
    let second = session.prepare("SELECT * FROM t WHERE id = $1").expect("2");
    let third = session.prepare("SELECT * FROM t WHERE id = $1").expect("3");
    assert_eq!(session.prepared_len(), 2);
    assert!(session.execute(first.id, &[ParamValue::Int(1)]).is_err());
    assert!(session.execute(second.id, &[ParamValue::Int(1)]).is_ok());
    assert!(session.execute(third.id, &[ParamValue::Int(1)]).is_ok());
}

#[test] // @spec AC-0215-04
fn test_ac_0215_04_wasm_conformance() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("native.data");
    let mut native = Database::open(DbConfig::new(&path, 64)).expect("native");
    native
        .create_table(
            "t",
            vec![
                ColumnDef {
                    name: "id".to_string(),
                    col_type: ColumnType::Int,
                },
                ColumnDef {
                    name: "name".to_string(),
                    col_type: ColumnType::Text,
                },
            ],
        )
        .expect("create");
    native
        .execute("INSERT INTO t (id, name) VALUES (1, 'uno'), (2, 'dos')")
        .expect("insert");
    let native_rows = native
        .execute("SELECT * FROM t WHERE id = 2")
        .expect("select");

    let (_dir, mut session) = open_session("conformance", 8);
    session
        .database_mut()
        .execute("INSERT INTO t (id, name) VALUES (1, 'uno'), (2, 'dos')")
        .expect("insert");
    let info = session
        .prepare("SELECT * FROM t WHERE id = $1")
        .expect("prepare");
    let wasm_rows = session
        .execute(info.id, &[ParamValue::Int(2)])
        .expect("select");
    assert_eq!(wasm_rows, native_rows);
}
