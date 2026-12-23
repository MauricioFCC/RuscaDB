//! Helpers internos del ABI C de `ruscadb-ffi` (SPEC-0263).
//!
//! Factorizan validacion de argumentos, serializacion JSON y registro de
//! handles para evitar duplicacion entre wrappers `extern "C"`.

use super::*;

/// Valida y extrae el SQL de un puntero C.
///
/// Args:
///     sql: C string con la consulta RQL.
///     fname: Nombre de la funcion C para el error accionable.
///
/// Returns:
///     `Ok(query)` o [`RC_NULL_POINTER`] tras fijar `last_error`.
pub(super) fn sql_query_arg(sql: *const c_char, fname: &str) -> Result<String, c_int> {
    if sql.is_null() {
        set_last_error(&format!("{fname}: sql nulo"));
        return Err(RC_NULL_POINTER);
    }
    // SAFETY: `sql` es un C string valido por contrato ABI.
    Ok(unsafe { CStr::from_ptr(sql) }
        .to_string_lossy()
        .into_owned())
}

/// Serializa filas como JSON y las escribe en `out_buf`.
pub(super) fn write_rows_json(
    rows: &[ruscadb::Row],
    out_buf: *mut c_char,
    buf_len: usize,
) -> c_int {
    let json = serde_json::to_string(rows).unwrap_or_else(|_| "[]".to_string());
    write_string_out(&json, out_buf, buf_len)
}

/// Serializa lineas de `EXPLAIN` como JSON y las escribe en `out_buf`.
pub(super) fn write_lines_json(lines: &[String], out_buf: *mut c_char, buf_len: usize) -> c_int {
    let json = serde_json::to_string(lines).unwrap_or_else(|_| "[]".to_string());
    write_string_out(&json, out_buf, buf_len)
}

/// Registra un `Database` abierto como handle C y lo escribe en `out_handle`.
///
/// Args:
///     database: Base ya abierta.
///     data_path: Ruta de datos del handle.
///     out_handle: Destino validado no nulo por el wrapper C.
pub(super) fn store_handle(
    database: Database,
    data_path: PathBuf,
    out_handle: *mut *mut RuscadbHandle,
) {
    let handle = Box::new(RuscadbHandle {
        magic: HANDLE_MAGIC,
        data_path,
        database: Mutex::new(database),
        prepared: Mutex::new(PreparedCache::default()),
    });
    let raw = Box::into_raw(handle);
    register(raw as usize);
    // SAFETY: `out_handle` fue comprobado no nulo por el wrapper C.
    unsafe { core::ptr::write(out_handle, raw) };
}

/// Valida y extrae `(tabla, RecordId)` de argumentos C.
///
/// Args:
///     table: C string con el nombre de la tabla.
///     rid: C string con el id de la fila.
///     fname: Nombre de la funcion C para el error accionable.
///
/// Returns:
///     `Ok((table_name, record_id))` o el codigo C de error tras fijar
///     `last_error`.
pub(super) fn record_args(
    table: *const c_char,
    rid: *const c_char,
    fname: &str,
) -> Result<(String, ruscadb::RecordId), c_int> {
    if table.is_null() || rid.is_null() {
        set_last_error(&format!("{fname}: puntero nulo"));
        return Err(RC_NULL_POINTER);
    }
    // SAFETY: los punteros no nulos son C strings validos por contrato ABI.
    let table_name = unsafe { CStr::from_ptr(table) }
        .to_string_lossy()
        .into_owned();
    let rid_text = unsafe { CStr::from_ptr(rid) }
        .to_string_lossy()
        .into_owned();
    let record_id = match ruscadb::RecordId::from_string(&rid_text) {
        Ok(id) => id,
        Err(error) => {
            set_last_error(&format!("{fname}: id invalido: {error}"));
            return Err(RC_DOMAIN_ERROR);
        }
    };
    Ok((table_name, record_id))
}

/// Valida los punteros `(table, query)` y devuelve el nombre de tabla.
///
/// Args:
///     table: C string con la tabla.
///     query: Puntero a los floats de la consulta.
///     fname: Nombre de la funcion C para el error accionable.
///
/// Returns:
///     `Ok(table_name)` o [`RC_NULL_POINTER`] tras fijar `last_error`.
pub(super) fn table_and_query_check(
    table: *const c_char,
    query: *const f32,
    fname: &str,
) -> Result<String, c_int> {
    if table.is_null() || query.is_null() {
        set_last_error(&format!("{fname}: puntero nulo (table/query)"));
        return Err(RC_NULL_POINTER);
    }
    // SAFETY: `table` es un C string valido por contrato ABI.
    Ok(unsafe { CStr::from_ptr(table) }
        .to_string_lossy()
        .into_owned())
}
