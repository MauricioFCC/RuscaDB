//! Reactor WASI de RuscaDB para navegador (SPEC-0215).
//!
//! Expone una ABI C mínima (`rdb_alloc`/`rdb_call`/`rdb_free`) sobre
//! [`ruscadb_wasm::WasmSession`]. El navegador instancia el `.wasm` con el shim
//! WASI de JS y llama a estas funciones; el motor (PagedFile + WAL + MVCC) vive
//! dentro del módulo WASM.
//!
//! Este crate es la única frontera con `unsafe` (lectura/escritura de buffers
//! lineales del módulo); el resto del workspace mantiene `forbid(unsafe_code)`.

#![allow(unsafe_code)]

use std::cell::RefCell;

use ruscadb::{ColumnDef, ColumnType};
use ruscadb_wasm::{WasmSession, session_error_json};
use serde_json::{Value, json};

thread_local! {
    /// Sesión única por instancia del módulo (un worker por pestaña).
    static SESSION: RefCell<Option<WasmSession>> = const { RefCell::new(None) };
    /// Buffer de respuesta vivo hasta la siguiente llamada.
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Reserva `len` bytes lineales y devuelve el puntero.
#[unsafe(no_mangle)]
pub extern "C" fn rdb_alloc(len: usize) -> *mut u8 {
    let mut buffer = vec![0u8; len];
    let pointer = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    pointer
}

/// Libera un buffer reservado con [`rdb_alloc`].
///
/// # Safety
/// `pointer` debe venir de `rdb_alloc(len)` y no haberse liberado antes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rdb_free(pointer: *mut u8, len: usize) {
    if pointer.is_null() || len == 0 {
        return;
    }
    // SAFETY: contrato de la función (buffer de `rdb_alloc`).
    drop(unsafe { Vec::from_raw_parts(pointer, len, len) });
}

/// Ejecuta un comando JSON y devuelve la longitud de la respuesta.
///
/// # Safety
/// `pointer` debe apuntar a `len` bytes legibles del módulo.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rdb_call(pointer: *const u8, len: usize) -> usize {
    if pointer.is_null() {
        return store_result(&session_error_json("abi", "puntero nulo"));
    }
    // SAFETY: contrato de la función (bytes del llamador).
    let bytes = unsafe { std::slice::from_raw_parts(pointer, len) };
    let input = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => return store_result(&session_error_json("json", &error.to_string())),
    };
    store_result(&dispatch(input))
}

/// Puntero del buffer de respuesta de la última llamada.
#[unsafe(no_mangle)]
pub extern "C" fn rdb_result_ptr() -> *const u8 {
    RESULT.with(|result| result.borrow().as_ptr())
}

/// Longitud del buffer de respuesta de la última llamada.
#[unsafe(no_mangle)]
pub extern "C" fn rdb_result_len() -> usize {
    RESULT.with(|result| result.borrow().len())
}

/// Guarda `text` en el buffer estático y devuelve su longitud.
fn store_result(text: &str) -> usize {
    RESULT.with(|result| {
        let mut result = result.borrow_mut();
        result.clear();
        result.extend_from_slice(text.as_bytes());
        result.len()
    })
}

/// Despacha un comando JSON.
fn dispatch(input: &str) -> String {
    let command: Value = match serde_json::from_str(input) {
        Ok(command) => command,
        Err(error) => return session_error_json("json", &format!("JSON inválido: {error}")),
    };
    match command
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "open" => open(&command),
        "create_table" => create_table(&command),
        "prepare" => with_session(|session| {
            session.prepare_json(
                command
                    .get("sql")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )
        }),
        "execute" => execute(&command),
        "close_statement" => with_session(|session| {
            session.close_statement_json(
                command
                    .get("statement")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
            )
        }),
        "close_session" => {
            SESSION.with(|session| {
                session.borrow_mut().take();
            });
            json!({ "ok": true }).to_string()
        }
        "capabilities" => json!({
            "ok": true,
            "engine": true,
            "prepared": true,
            "vfs": ["wasi-shim", "indexeddb"],
            "max_prepared_lru": true,
        })
        .to_string(),
        other => session_error_json("op", &format!("operación desconocida: {other}")),
    }
}

/// Abre la sesión.
fn open(command: &Value) -> String {
    let path = command
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("/tmp/ruscadb.data");
    let pool = command.get("pool").and_then(Value::as_u64).unwrap_or(64) as usize;
    let max_prepared = command
        .get("max_prepared")
        .and_then(Value::as_u64)
        .unwrap_or(8) as usize;
    match WasmSession::open(path, pool, max_prepared) {
        Ok(session) => {
            SESSION.with(|slot| {
                *slot.borrow_mut() = Some(session);
            });
            json!({ "ok": true }).to_string()
        }
        Err(error) => session_error_json("open", &error.to_string()),
    }
}

/// Crea una tabla con columnas `{name,type}`.
fn create_table(command: &Value) -> String {
    let name = command
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(columns) = command.get("columns").and_then(Value::as_array) else {
        return session_error_json("create_table", "columns debe ser un arreglo");
    };
    let mut defs = Vec::with_capacity(columns.len());
    for column in columns {
        let column_name = column
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let kind = column
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(col_type) = column_type(kind) else {
            return session_error_json("create_table", &format!("tipo desconocido: {kind}"));
        };
        defs.push(ColumnDef {
            name: column_name.to_string(),
            col_type,
        });
    }
    with_session(
        |session| match session.database_mut().create_table(name, defs) {
            Ok(()) => json!({ "ok": true }).to_string(),
            Err(error) => session_error_json("create_table", &error.to_string()),
        },
    )
}

/// Ejecuta un statement preparado.
fn execute(command: &Value) -> String {
    let statement = command
        .get("statement")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let params = command
        .get("params")
        .map(Value::to_string)
        .unwrap_or_else(|| "[]".to_string());
    with_session(|session| session.execute_json(statement, &params))
}

/// Ejecuta `f` con la sesión abierta o devuelve error.
fn with_session(f: impl FnOnce(&mut WasmSession) -> String) -> String {
    SESSION.with(|slot| match slot.borrow_mut().as_mut() {
        Some(session) => f(session),
        None => session_error_json("session", "sesión no abierta"),
    })
}

/// Mapea el tipo JSON al tipo de columna del motor.
fn column_type(kind: &str) -> Option<ColumnType> {
    match kind {
        "int" | "integer" => Some(ColumnType::Int),
        "float" | "double" | "real" => Some(ColumnType::Float),
        "text" | "string" => Some(ColumnType::Text),
        "bool" | "boolean" => Some(ColumnType::Bool),
        _ => None,
    }
}
