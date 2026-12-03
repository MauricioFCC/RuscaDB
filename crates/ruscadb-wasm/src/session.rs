//! Sesión preparada sobre el motor relacional real en WASI/WASM (SPEC-0215).
//!
//! `WasmSession` envuelve [`ruscadb::Database`] (PagedFile + WAL + MVCC) en un
//! filesystem WASI y expone `prepare`/`execute` con handles opacos, params
//! tipados y cache LRU acotada. El motor es el mismo del host: no hay un
//! intérprete SQL duplicado.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

use ruscadb::{Database, DbConfig, ParamValue, PreparedHandle, Row, ScalarValue};
use ruscadb_core::RuscaError;
use serde_json::{Value, json};

/// Handle opaco de una sentencia preparada dentro de una sesión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreparedInfo {
    /// Id estable dentro de la sesión (nunca se reutiliza).
    pub id: u64,
    /// Número de parámetros esperados.
    pub param_count: usize,
    /// `true` si el handle reutiliza el AST parseado (SPEC-0211).
    pub ast_reused: bool,
}

/// Entrada de la cache LRU.
struct PreparedEntry {
    /// Handle real del motor.
    handle: PreparedHandle,
    /// Texto original (diagnóstico/auditoría).
    sql: String,
}

/// Sesión WASI/WASM con motor relacional y sentencias preparadas.
pub struct WasmSession {
    /// Motor completo (heap, WAL, MVCC, índices).
    db: Database,
    /// Statements vivos por id.
    prepared: BTreeMap<u64, PreparedEntry>,
    /// Orden LRU (frente = menos usado).
    lru: VecDeque<u64>,
    /// Siguiente id (monótono).
    next_id: u64,
    /// Cota de statements vivos.
    max_prepared: usize,
}

impl WasmSession {
    /// Abre una sesión sobre `path` (fichero de datos WASI o nativo).
    ///
    /// Args:
    ///     path: Ruta del `.data`; en WASI debe estar bajo un preopen.
    ///     pool_capacity: Marcos del buffer pool (>= 1).
    ///     max_prepared: Statements vivos máximos (`0` se normaliza a 1).
    ///
    /// Returns:
    ///     Sesión lista para `prepare`/`execute`.
    ///
    /// Errors:
    ///     Las del motor al abrir (I/O, manifiesto, WAL).
    pub fn open(
        path: impl AsRef<Path>,
        pool_capacity: usize,
        max_prepared: usize,
    ) -> Result<Self, RuscaError> {
        let mut config = DbConfig::new(path.as_ref(), pool_capacity);
        // WASI puede no soportar `try_lock`; una sesión por worker.
        config.skip_lock = true;
        let db = Database::open(config)?;
        Ok(Self {
            db,
            prepared: BTreeMap::new(),
            lru: VecDeque::new(),
            next_id: 1,
            max_prepared: max_prepared.max(1),
        })
    }

    /// Acceso mutable al motor (setup, DDL, diagnóstico en tests).
    pub fn database_mut(&mut self) -> &mut Database {
        &mut self.db
    }

    /// Statements vivos en la cache.
    pub fn prepared_len(&self) -> usize {
        self.prepared.len()
    }

    /// Cota configurada de statements.
    pub fn max_prepared(&self) -> usize {
        self.max_prepared
    }

    /// Prepara `sql` y devuelve su handle.
    ///
    /// Args:
    ///     sql: Consulta con marcadores `$1..$n` o `?`.
    ///
    /// Returns:
    ///     Id, aridad y si reutiliza AST.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si la consulta/marcadores son inválidos.
    pub fn prepare(&mut self, sql: &str) -> Result<PreparedInfo, RuscaError> {
        let handle = self.db.prepare(sql)?;
        let info = PreparedInfo {
            id: self.next_id,
            param_count: handle.param_count(),
            ast_reused: handle.ast_reused(),
        };
        self.next_id += 1;
        while self.prepared.len() >= self.max_prepared {
            let Some(evicted) = self.lru.pop_front() else {
                break;
            };
            self.prepared.remove(&evicted);
        }
        self.lru.push_back(info.id);
        self.prepared.insert(
            info.id,
            PreparedEntry {
                handle,
                sql: sql.to_string(),
            },
        );
        Ok(info)
    }

    /// Ejecuta un statement con parámetros tipados.
    ///
    /// Args:
    ///     id: Handle devuelto por [`Self::prepare`].
    ///     params: Valores en orden de marcador.
    ///
    /// Returns:
    ///     Filas del `SELECT` (vacío para DML sin `RETURNING`).
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el id no existe o la aridad/tipo no
    ///     cuadra; las del motor al ejecutar.
    pub fn execute(&mut self, id: u64, params: &[ParamValue]) -> Result<Vec<Row>, RuscaError> {
        self.touch(id);
        let entry = self.prepared.get(&id).ok_or_else(|| {
            RuscaError::InvalidConfig(format!(
                "statement {id} no existe o fue desalojado por LRU (max={})",
                self.max_prepared
            ))
        })?;
        self.db.execute_prepared(&entry.handle, params)
    }

    /// Cierra un statement (idempotente).
    pub fn close_statement(&mut self, id: u64) -> bool {
        self.lru.retain(|candidate| *candidate != id);
        self.prepared.remove(&id).is_some()
    }

    /// Texto original de un statement vivo.
    pub fn query(&self, id: u64) -> Option<&str> {
        self.prepared.get(&id).map(|entry| entry.sql.as_str())
    }

    /// Prepara y responde JSON.
    pub fn prepare_json(&mut self, sql: &str) -> String {
        match self.prepare(sql) {
            Ok(info) => json!({
                "ok": true,
                "id": info.id,
                "param_count": info.param_count,
                "ast_reused": info.ast_reused,
            })
            .to_string(),
            Err(error) => session_error_json("prepare", &error.to_string()),
        }
    }

    /// Ejecuta params JSON y responde JSON.
    pub fn execute_json(&mut self, id: u64, params_json: &str) -> String {
        let params = match params_from_json(params_json) {
            Ok(params) => params,
            Err(error) => return session_error_json("params", &error),
        };
        match self.execute(id, &params) {
            Ok(rows) => {
                let values: Vec<Value> = rows.iter().map(row_json).collect();
                json!({
                    "ok": true,
                    "rows": values,
                    "row_count": rows.len(),
                })
                .to_string()
            }
            Err(error) => session_error_json("execute", &error.to_string()),
        }
    }

    /// Cierra un statement y responde JSON.
    pub fn close_statement_json(&mut self, id: u64) -> String {
        let closed = self.close_statement(id);
        json!({ "ok": true, "closed": closed }).to_string()
    }

    /// Mueve `id` al final de la LRU.
    fn touch(&mut self, id: u64) {
        if let Some(position) = self.lru.iter().position(|candidate| *candidate == id) {
            self.lru.remove(position);
            self.lru.push_back(id);
        }
    }
}

/// Error JSON estable para la frontera WASM/JS.
pub fn session_error_json(code: &str, message: &str) -> String {
    json!({
        "ok": false,
        "error": {
            "code": code,
            "message": message,
            "where": "ruscadb-wasm/session",
        }
    })
    .to_string()
}

/// Convierte el arreglo JSON de parámetros a [`ParamValue`].
///
/// Acepta `[{"type":"int","value":1}, ...]` y escalares JSON
/// (`1`, `1.5`, `"x"`, `true`, `null`).
pub fn params_from_json(input: &str) -> Result<Vec<ParamValue>, String> {
    let value: Value =
        serde_json::from_str(input).map_err(|error| format!("JSON inválido: {error}"))?;
    let array = value
        .as_array()
        .ok_or_else(|| "params debe ser un arreglo JSON".to_string())?;
    array.iter().map(param_from_value).collect()
}

/// Convierte un valor JSON individual a [`ParamValue`].
fn param_from_value(value: &Value) -> Result<ParamValue, String> {
    if let Some(object) = value.as_object() {
        let kind = object
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| "param objeto sin 'type'".to_string())?;
        let raw = object.get("value");
        return match kind {
            "int" | "integer" => raw
                .and_then(Value::as_i64)
                .map(ParamValue::Int)
                .ok_or_else(|| "param int sin value i64".to_string()),
            "float" | "double" => raw
                .and_then(Value::as_f64)
                .map(ParamValue::Float)
                .ok_or_else(|| "param float sin value f64".to_string()),
            "text" | "string" => raw
                .and_then(Value::as_str)
                .map(|text| ParamValue::Text(text.to_string()))
                .ok_or_else(|| "param text sin value string".to_string()),
            "bool" | "boolean" => raw
                .and_then(Value::as_bool)
                .map(ParamValue::Bool)
                .ok_or_else(|| "param bool sin value boolean".to_string()),
            "null" => Ok(ParamValue::Null),
            other => Err(format!("tipo de param desconocido: {other}")),
        };
    }
    match value {
        Value::Null => Ok(ParamValue::Null),
        Value::Bool(flag) => Ok(ParamValue::Bool(*flag)),
        Value::String(text) => Ok(ParamValue::Text(text.clone())),
        Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                Ok(ParamValue::Int(int))
            } else if let Some(float) = number.as_f64() {
                Ok(ParamValue::Float(float))
            } else {
                Err("número JSON fuera de rango".to_string())
            }
        }
        _ => Err("param debe ser objeto {type,value} o escalar JSON".to_string()),
    }
}

/// Serializa una fila a objeto JSON.
fn row_json(row: &Row) -> Value {
    let mut object = serde_json::Map::new();
    for (column, value) in row {
        object.insert(column.clone(), scalar_json(value));
    }
    Value::Object(object)
}

/// Serializa un escalar del motor a JSON.
fn scalar_json(value: &ScalarValue) -> Value {
    match value {
        ScalarValue::Null => Value::Null,
        ScalarValue::Bool(flag) => Value::Bool(*flag),
        ScalarValue::Int(number) => json!(number),
        ScalarValue::UInt(number) => json!(number),
        ScalarValue::Float(number) => serde_json::Number::from_f64(*number)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        ScalarValue::Text(text) => Value::String(text.clone()),
        ScalarValue::Bytes(bytes) => json!(bytes),
        ScalarValue::TimestampMillis(millis) => json!(millis),
    }
}

#[cfg(feature = "wasm")]
mod bindings {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use serde_json::json;
    use wasm_bindgen::prelude::*;

    use super::{WasmSession, session_error_json};

    /// Estado JS de una sesión (single-thread por worker).
    struct JsState {
        /// Siguiente id de sesión.
        next: u64,
        /// Sesiones vivas.
        sessions: BTreeMap<u64, WasmSession>,
    }

    thread_local! {
        static STATE: RefCell<JsState> = const {
            RefCell::new(JsState {
                next: 1,
                sessions: BTreeMap::new(),
            })
        };
    }

    /// Ejecuta una operación con el estado JS.
    fn with_state<R>(f: impl FnOnce(&mut JsState) -> R) -> R {
        STATE.with(|state| f(&mut state.borrow_mut()))
    }

    /// Crea una sesión WASI/WASM y devuelve `{session}`.
    #[wasm_bindgen(js_name = wasmSessionNew)]
    pub fn wasm_session_new(path: &str, pool_capacity: usize, max_prepared: usize) -> String {
        match WasmSession::open(path, pool_capacity, max_prepared) {
            Ok(session) => with_state(|state| {
                let id = state.next;
                state.next += 1;
                state.sessions.insert(id, session);
                json!({ "ok": true, "session": id }).to_string()
            }),
            Err(error) => session_error_json("open", &error.to_string()),
        }
    }

    /// Prepara `sql` en `session`.
    #[wasm_bindgen(js_name = wasmPrepare)]
    pub fn wasm_prepare(session: u64, sql: &str) -> String {
        with_state(|state| match state.sessions.get_mut(&session) {
            Some(session) => session.prepare_json(sql),
            None => session_error_json("session", "sesión no existe o fue cerrada"),
        })
    }

    /// Ejecuta `statement` con params JSON.
    #[wasm_bindgen(js_name = wasmExecute)]
    pub fn wasm_execute(session: u64, statement: u64, params_json: &str) -> String {
        with_state(|state| match state.sessions.get_mut(&session) {
            Some(session) => session.execute_json(statement, params_json),
            None => session_error_json("session", "sesión no existe o fue cerrada"),
        })
    }

    /// Cierra un statement.
    #[wasm_bindgen(js_name = wasmCloseStatement)]
    pub fn wasm_close_statement(session: u64, statement: u64) -> String {
        with_state(|state| match state.sessions.get_mut(&session) {
            Some(session) => session.close_statement_json(statement),
            None => session_error_json("session", "sesión no existe o fue cerrada"),
        })
    }

    /// Cierra la sesión y libera el motor.
    #[wasm_bindgen(js_name = wasmSessionClose)]
    pub fn wasm_session_close(session: u64) -> String {
        let closed = with_state(|state| state.sessions.remove(&session).is_some());
        json!({ "ok": true, "closed": closed }).to_string()
    }

    /// Capacidades del build WASM.
    #[wasm_bindgen(js_name = wasmCapabilities)]
    pub fn wasm_capabilities() -> String {
        json!({
            "ok": true,
            "engine": true,
            "prepared": true,
            "vfs": ["wasi"],
            "max_prepared_lru": true,
        })
        .to_string()
    }
}
