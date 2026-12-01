//! SPEC-0211 — Prepared statements en el C-ABI (paridad engine ↔ FFI).
//!
//! Verifica el contrato público: prepare/execute_prepared/free, parámetros
//! tipados (sin interpolar SQL), aridad, ciclo de vida, capacidades y la
//! superficie del wrapper Python.

#![allow(clippy::expect_used)]

use std::ffi::{CString, c_char};
use std::path::Path;

use ruscadb_ffi::{
    RC_DOMAIN_ERROR, RC_INVALID_HANDLE, RC_NULL_POINTER, RC_OK, RuscadbHandle,
    ruscadb_capabilities, ruscadb_create_table, ruscadb_execute_prepared, ruscadb_insert_record,
    ruscadb_open, ruscadb_prepare, ruscadb_prepare_free,
};

/// CString sin NUL interno.
fn c(text: &str) -> CString {
    CString::new(text).expect("sin NUL")
}

/// Abre un handle FFI y crea `t(id INT, name TEXT)` con la fila 42.
fn open_seeded(path: &Path) -> *mut RuscadbHandle {
    let path_text = c(path.to_str().expect("ruta utf8"));
    let mut handle: *mut RuscadbHandle = std::ptr::null_mut();
    assert_eq!(ruscadb_open(path_text.as_ptr(), 64, &mut handle), RC_OK);
    let table = c("t");
    let columns = c(r#"[{"name":"id","type":"Int"},{"name":"name","type":"Text"}]"#);
    assert_eq!(
        ruscadb_create_table(handle, table.as_ptr(), columns.as_ptr()),
        RC_OK
    );
    let record = c(r#"{"scalars":{"id":42,"name":"answer"}}"#);
    assert_eq!(
        ruscadb_insert_record(handle, table.as_ptr(), record.as_ptr()),
        RC_OK
    );
    handle
}

/// Prepara `sql` y devuelve el id.
fn prepare(handle: *mut RuscadbHandle, sql: &str) -> u64 {
    let sql = c(sql);
    let mut stmt = 0u64;
    assert_eq!(
        ruscadb_prepare(handle, sql.as_ptr(), &mut stmt),
        RC_OK,
        "prepare {sql:?}"
    );
    assert_ne!(stmt, 0);
    stmt
}

/// Ejecuta un statement preparado y devuelve (código, JSON).
fn execute_prepared(handle: *mut RuscadbHandle, stmt: u64, params: &str) -> (i32, String) {
    let params = c(params);
    let mut buffer = vec![0u8; 1 << 16];
    let rc = ruscadb_execute_prepared(
        handle,
        stmt,
        params.as_ptr(),
        buffer.as_mut_ptr() as *mut c_char,
        buffer.len(),
    );
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    (rc, String::from_utf8_lossy(&buffer[..end]).into_owned())
}

/// Cuenta las filas de un JSON de resultados.
fn rows(json: &str) -> Vec<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(json)
        .expect("json de filas")
        .as_array()
        .expect("array")
        .clone()
}

/// AC-0211-01 — prepare → execute devuelve la fila 42.
#[test] // @spec AC-0211-01
fn test_ac_0211_01_ffi_roundtrip() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = open_seeded(&dir.path().join("roundtrip.db"));
    let stmt = prepare(handle, "SELECT * FROM t WHERE id = $1");
    let (rc, json) = execute_prepared(handle, stmt, r#"[{"type":"int","value":42}]"#);
    assert_eq!(rc, RC_OK);
    let rows = rows(&json);
    assert_eq!(rows.len(), 1, "{json}");
    assert_eq!(rows[0]["id"]["Int"], 42);
}

/// AC-0211-02 — el mismo statement se reutiliza con params distintos.
#[test] // @spec AC-0211-02
fn test_ac_0211_02_plan_reuse() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = open_seeded(&dir.path().join("reuse.db"));
    let stmt = prepare(handle, "SELECT * FROM t WHERE id = $1");
    let (rc, json) = execute_prepared(handle, stmt, r#"[{"type":"int","value":42}]"#);
    assert_eq!(rc, RC_OK);
    assert_eq!(rows(&json).len(), 1);
    let (rc, json) = execute_prepared(handle, stmt, r#"[{"type":"int","value":7}]"#);
    assert_eq!(rc, RC_OK);
    assert_eq!(rows(&json).len(), 0);
    // El id sigue vivo tras dos binds (el AST se preparó una sola vez).
    let (rc, _) = execute_prepared(handle, stmt, r#"[{"type":"int","value":42}]"#);
    assert_eq!(rc, RC_OK);
}

/// AC-0211-03 — un texto malicioso se trata como valor literal.
#[test] // @spec AC-0211-03
fn test_ac_0211_03_injection_is_value() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = open_seeded(&dir.path().join("injection.db"));
    let stmt = prepare(handle, "SELECT * FROM t WHERE name = $1");
    let (rc, json) = execute_prepared(
        handle,
        stmt,
        r#"[{"type":"text","value":"answer' OR '1'='1"}]"#,
    );
    assert_eq!(rc, RC_OK);
    assert!(rows(&json).is_empty(), "sin inyeccion: {json}");
}

/// AC-0211-04 — aridad incorrecta devuelve RC_DOMAIN_ERROR.
#[test] // @spec AC-0211-04
fn test_ac_0211_04_arity_error() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = open_seeded(&dir.path().join("arity.db"));
    let stmt = prepare(handle, "SELECT * FROM t WHERE id = $1");
    for params in [
        "[]",
        r#"[{"type":"int","value":1},{"type":"int","value":2}]"#,
    ] {
        let (rc, _) = execute_prepared(handle, stmt, params);
        assert_eq!(rc, RC_DOMAIN_ERROR, "{params}");
    }
}

/// AC-0211-05 — handle o stmt inválido no desreferencian memoria.
#[test] // @spec AC-0211-05
fn test_ac_0211_05_invalid_handle_and_stmt() {
    let sql = c("SELECT 1");
    let mut stmt = 0u64;
    assert_eq!(
        ruscadb_prepare(std::ptr::null_mut(), sql.as_ptr(), &mut stmt),
        RC_NULL_POINTER
    );
    // Puntero no registrado (no se desreferencia).
    let bogus = 0xDEAD_BEEFu64 as *mut RuscadbHandle;
    assert_eq!(
        ruscadb_prepare(bogus, sql.as_ptr(), &mut stmt),
        RC_INVALID_HANDLE
    );

    let dir = tempfile::tempdir().expect("dir");
    let handle = open_seeded(&dir.path().join("invalid.db"));
    let (rc, _) = execute_prepared(handle, 9_999, "[]");
    assert_eq!(rc, RC_DOMAIN_ERROR);
}

/// AC-0211-06 — liberar y reutilizar un statement no corrompe el cache.
#[test] // @spec AC-0211-06
fn test_ac_0211_06_free_lifecycle() {
    let dir = tempfile::tempdir().expect("dir");
    let handle = open_seeded(&dir.path().join("free.db"));
    let stmt = prepare(handle, "SELECT * FROM t WHERE id = $1");
    assert_eq!(ruscadb_prepare_free(handle, stmt), RC_OK);
    let (rc, _) = execute_prepared(handle, stmt, r#"[{"type":"int","value":42}]"#);
    assert_eq!(rc, RC_DOMAIN_ERROR);
    // Doble free: error controlado, sin corromper el cache.
    assert_eq!(ruscadb_prepare_free(handle, stmt), RC_DOMAIN_ERROR);
    // Otro statement sigue funcionando.
    let other = prepare(handle, "SELECT * FROM t");
    let (rc, _) = execute_prepared(handle, other, "[]");
    assert_eq!(rc, RC_OK);
}

/// AC-0211-07 — capacidades y símbolos preparados disponibles.
#[test] // @spec AC-0211-07
fn test_ac_0211_07_capabilities_parity() {
    let required = ruscadb_capabilities(std::ptr::null_mut(), 0);
    assert!(required > 0);
    let mut buffer = vec![0u8; required + 1];
    let written = ruscadb_capabilities(buffer.as_mut_ptr() as *mut c_char, buffer.len());
    assert_eq!(written, required);
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(required);
    let json = String::from_utf8_lossy(&buffer[..end]);
    for symbol in [
        "ruscadb_prepare",
        "ruscadb_execute_prepared",
        "ruscadb_prepare_free",
        "ruscadb_search_quantized",
        "ruscadb_search_filtered",
        "ruscadb_version",
    ] {
        assert!(json.contains(symbol), "{json}");
    }
    assert!(json.contains("\"prepared\":true"), "{json}");
}

/// AC-0211-09 — el wrapper Node expone prepared statements.
#[test] // @spec AC-0211-09
fn test_ac_0211_09_node_binding_parity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let wrapper = std::fs::read_to_string(root.join("bindings").join("node").join("ruscadb.js"))
        .expect("wrapper Node");
    for needle in [
        "ruscadb_prepare",
        "ruscadb_execute_prepared",
        "ruscadb_prepare_free",
        "prepare(handle, sql)",
        "executePrepared(handle, stmt",
        "prepareFree(handle, stmt)",
    ] {
        assert!(wrapper.contains(needle), "wrapper Node sin '{needle}'");
    }
}
#[test] // @spec AC-0211-08
fn test_ac_0211_08_python_binding_parity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let wrapper = std::fs::read_to_string(root.join("bindings").join("python").join("ruscadb.py"))
        .expect("wrapper Python");
    for needle in [
        "ruscadb_prepare",
        "ruscadb_execute_prepared",
        "ruscadb_prepare_free",
        "def prepare(",
        "def execute_prepared(",
        "class PreparedStatement",
        "class Connection",
    ] {
        assert!(wrapper.contains(needle), "wrapper sin '{needle}'");
    }
}
