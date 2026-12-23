//! Smoke test real del motor en `wasm32-wasip1` (SPEC-0215).
//!
//! Abre un `Database` sobre un fichero WASI, crea una tabla, ejecuta un
//! `INSERT` preparado y un `SELECT` preparado, e imprime las filas.

#![allow(clippy::expect_used)]

#[cfg(feature = "engine")]
fn main() {
    use ruscadb::{ColumnDef, ColumnType, ParamValue};
    use ruscadb_wasm::WasmSession;

    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/ruscadb-wasi.data".to_string());
    // Preflight WASI: crear, escribir, sync y rename (lo que usa el motor).
    {
        use std::io::Write;
        let pre = "/tmp/ruscadb-preflight";
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(pre)
            .expect("preflight create");
        file.write_all(b"ok").expect("preflight write");
        file.sync_all().expect("preflight sync");
        drop(file);
        std::fs::rename(pre, "/tmp/ruscadb-preflight2").expect("preflight rename");
        let len = std::fs::metadata("/tmp/ruscadb-preflight2")
            .expect("preflight metadata")
            .len();
        assert_eq!(len, 2);
        println!("WASI_PREFLIGHT_OK");
    }
    let mut session = WasmSession::open(&path, 64, 8).expect("open wasm session");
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
        .expect("create table");

    let insert = session
        .prepare("INSERT INTO t (id, name) VALUES ($1, $2)")
        .expect("prepare insert");
    session
        .execute(
            insert.id,
            &[ParamValue::Int(1), ParamValue::Text("wasm".to_string())],
        )
        .expect("insert");

    let select = session
        .prepare("SELECT * FROM t WHERE id = $1")
        .expect("prepare select");
    let rows = session
        .execute(select.id, &[ParamValue::Int(1)])
        .expect("select");
    assert_eq!(rows.len(), 1, "el SELECT preparado debe devolver 1 fila");
    println!("WASI_PREPARED_ROWS={}", rows.len());
    println!("{}", session.execute_json(select.id, "[1]"));
}

#[cfg(not(feature = "engine"))]
fn main() {
    println!("WASI_PREPARED_SKIPPED: falta --features engine");
}
