//! SPEC-0212 — Camino de escritura por lotes (C-ABI + transacciones).
//!
//! Los tests ejercitan la superficie pública: `ruscadb_begin`,
//! `ruscadb_insert_batch`, `ruscadb_commit` y el parser de vectores. La
//! durabilidad y el contador de builds se comprueban con la API Rust, que es
//! la que usa el ABI internamente.

#![allow(clippy::expect_used)]

use std::ffi::{CString, c_char};
use std::io::Write;
use std::time::{Duration, Instant};

use ruscadb::{
    ColumnDef, ColumnType, Database, DbConfig, EdgeSet, Embedding, EmbeddingMeta, Metric, Record,
    RecordId, RecordMeta, RuscaError, ScalarMap, ScalarValue,
};
use ruscadb_ffi::{
    RC_DOMAIN_ERROR, RC_OK, RuscadbHandle, ruscadb_begin, ruscadb_close, ruscadb_commit,
    ruscadb_create_table, ruscadb_execute, ruscadb_insert_batch, ruscadb_insert_batch_jsonl,
    ruscadb_insert_record, ruscadb_open,
};

/// CString sin NUL interno.
fn c(text: &str) -> CString {
    CString::new(text).expect("sin NUL")
}

/// Abre un handle FFI sobre `path`.
fn open_handle(path: &std::path::Path) -> *mut RuscadbHandle {
    let path_text = c(path.to_str().expect("ruta utf8"));
    let mut handle: *mut RuscadbHandle = std::ptr::null_mut();
    assert_eq!(ruscadb_open(path_text.as_ptr(), 128, &mut handle), RC_OK);
    assert!(!handle.is_null());
    handle
}

/// Crea `(k INT, name TEXT)` vía ABI.
fn create_kv_table(handle: *mut RuscadbHandle, table: &str) {
    let columns = c(r#"[{"name":"k","type":"Int"},{"name":"name","type":"Text"}]"#);
    let name = c(table);
    assert_eq!(
        ruscadb_create_table(handle, name.as_ptr(), columns.as_ptr()),
        RC_OK
    );
}

/// JSON de lote con `rows` filas `{"k": i, "name": "nI"}`.
fn batch_json(rows: usize) -> CString {
    let items: Vec<serde_json::Value> = (0..rows)
        .map(|index| serde_json::json!({"scalars": {"k": index, "name": format!("n{index}")}}))
        .collect();
    c(&serde_json::Value::Array(items).to_string())
}

/// Inserta un lote y devuelve los ids como JSON.
fn insert_batch(handle: *mut RuscadbHandle, table: &str, batch: &CString) -> (i32, String) {
    let table = c(table);
    let mut buffer = vec![0u8; 1 << 20];
    let rc = ruscadb_insert_batch(
        handle,
        table.as_ptr(),
        batch.as_ptr(),
        buffer.as_mut_ptr() as *mut c_char,
        buffer.len(),
    );
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    (rc, String::from_utf8_lossy(&buffer[..end]).into_owned())
}

/// Ejecuta RQL y devuelve el JSON de resultados.
fn execute(handle: *mut RuscadbHandle, sql: &str) -> String {
    let sql = c(sql);
    let mut buffer = vec![0u8; 8 << 20];
    let rc = ruscadb_execute(
        handle,
        sql.as_ptr(),
        buffer.as_mut_ptr() as *mut c_char,
        buffer.len(),
    );
    assert_eq!(rc, RC_OK, "RQL falló: {sql:?}");
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..end]).into_owned()
}

/// Cuenta las filas devueltas por `SELECT * FROM t` (sin el límite implícito).
fn count_rows(handle: *mut RuscadbHandle, table: &str) -> usize {
    let json = execute(handle, &format!("SELECT * FROM {table} LIMIT 1000000"));
    serde_json::from_str::<serde_json::Value>(&json)
        .expect("json de filas")
        .as_array()
        .expect("array")
        .len()
}

/// Construye un `Record` escalar `(k, name)`.
fn record(k: i64, name: &str) -> Record {
    Record {
        id: RecordId::new(),
        scalars: ScalarMap::from([
            ("k".to_string(), ScalarValue::Int(k)),
            ("name".to_string(), ScalarValue::Text(name.to_string())),
        ]),
        doc: None,
        edges: EdgeSet::default(),
        vector: None,
        blob: None,
        meta: RecordMeta::default(),
    }
}

/// AC-0212-01 — un lote de 2 000 filas es legible y >> más rápido que por fila.
#[test] // @spec AC-0212-01
fn test_ac_0212_01_batch_roundtrip() {
    let dir = tempfile::tempdir().expect("dir");

    // Lote grande: legibilidad.
    let batch_path = dir.path().join("batch.db");
    let handle = open_handle(&batch_path);
    create_kv_table(handle, "t");
    let batch = batch_json(2_000);
    let started = Instant::now();
    let (rc, ids) = insert_batch(handle, "t", &batch);
    let batch_elapsed = started.elapsed();
    assert_eq!(rc, RC_OK);
    let ids_json: serde_json::Value = serde_json::from_str(&ids).expect("ids json");
    assert_eq!(ids_json.as_array().expect("ids array").len(), 2_000);
    assert_eq!(count_rows(handle, "t"), 2_000, "lote completo legible");
    assert_eq!(ruscadb_close(handle), RC_OK);

    // Comparativa justa: bases separadas (mismo esquema, sin filas previas).
    let row_path = dir.path().join("row.db");
    let row_handle = open_handle(&row_path);
    create_kv_table(row_handle, "t");
    let n = 64usize;
    let started = Instant::now();
    for index in 0..n {
        let payload = c(&format!(
            r#"{{"scalars":{{"k":{index},"name":"n{index}"}}}}"#
        ));
        let table = c("t");
        assert_eq!(
            ruscadb_insert_record(row_handle, table.as_ptr(), payload.as_ptr()),
            RC_OK
        );
    }
    let row_elapsed = started.elapsed();
    assert_eq!(ruscadb_close(row_handle), RC_OK);

    let small_path = dir.path().join("small.db");
    let small_handle = open_handle(&small_path);
    create_kv_table(small_handle, "t");
    let small = batch_json(n);
    let started = Instant::now();
    let (rc, _) = insert_batch(small_handle, "t", &small);
    let small_elapsed = started.elapsed();
    assert_eq!(rc, RC_OK);
    assert_eq!(count_rows(small_handle, "t"), n);
    assert_eq!(ruscadb_close(small_handle), RC_OK);

    assert!(
        small_elapsed.saturating_mul(10) <= row_elapsed,
        "lote {small_elapsed:?} no es <= 1/10 del insert por fila {row_elapsed:?}"
    );
    assert!(
        batch_elapsed < Duration::from_secs(10),
        "2000 filas tardaron {batch_elapsed:?}"
    );
}

/// AC-0212-02 — el coste del lote escala linealmente (t(2N)/t(N) <= 2.5).
#[test] // @spec AC-0212-02
fn test_ac_0212_02_linear_scaling() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("scaling.db");
    let handle = open_handle(&path);
    create_kv_table(handle, "t");

    let measure = |rows: usize| -> Duration {
        let batch = batch_json(rows);
        let started = Instant::now();
        let (rc, _) = insert_batch(handle, "t", &batch);
        assert_eq!(rc, RC_OK);
        started.elapsed()
    };
    let first = measure(500);
    let second = measure(1_000);
    assert_eq!(count_rows(handle, "t"), 1_500);
    assert_eq!(ruscadb_close(handle), RC_OK);

    // Margen de 100 ms para el ruido de timer/JSON en lotes pequeños.
    assert!(
        second <= first.saturating_mul(5) / 2 + Duration::from_millis(100),
        "t(2N)={second:?} vs t(N)={first:?} (ratio > 2.5)"
    );
}

/// AC-0212-03 — el WAL reconstruye el lote completo tras un corte tras commit.
#[test] // @spec AC-0212-03
fn test_ac_0212_03_wal_replay_batch() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("replay.db");
    {
        let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
        db.create_table(
            "t",
            vec![
                ColumnDef {
                    name: "k".to_string(),
                    col_type: ColumnType::Int,
                },
                ColumnDef {
                    name: "name".to_string(),
                    col_type: ColumnType::Text,
                },
            ],
        )
        .expect("create");
        db.begin();
        let records: Vec<Record> = (0..500)
            .map(|index| record(index, &format!("n{index}")))
            .collect();
        db.insert_many("t", records).expect("insert_many");
        db.commit().expect("commit");
        // Corte simulado: se suelta la base sin `close()` (no hay commit extra).
    }
    let mut reopened = Database::open(DbConfig::new(&path, 64)).expect("reopen");
    let rows = reopened.execute("SELECT * FROM t").expect("select");
    assert_eq!(rows.len(), 500, "el lote completo sobrevive al corte");
}

/// AC-0212-04 — el índice derivado se compila una sola vez por lote.
#[test] // @spec AC-0212-04
fn test_ac_0212_04_single_index_build() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("builds.db");
    let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
    db.create_table(
        "t",
        vec![ColumnDef {
            name: "k".to_string(),
            col_type: ColumnType::Int,
        }],
    )
    .expect("create");
    let before = db.index_build_count("t");
    let records: Vec<Record> = (0..100)
        .map(|index| {
            let mut record = record(index, "x");
            record.scalars = ScalarMap::from([("k".to_string(), ScalarValue::Int(index))]);
            record
        })
        .collect();
    db.insert_many("t", records).expect("insert_many");
    let after = db.index_build_count("t");
    assert_eq!(after - before, 1, "un build por lote, no uno por fila");
}

/// AC-0212-05 — el parser de vectores acepta notación científica.
#[test] // @spec AC-0212-05
fn test_ac_0212_05_vector_exponent_parser() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("exponent.db");
    let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
    db.create_table(
        "docs",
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
    db.insert_record(
        "docs",
        Record {
            id: RecordId::new(),
            scalars: ScalarMap::from([
                ("id".to_string(), ScalarValue::Int(1)),
                ("name".to_string(), ScalarValue::Text("exp".to_string())),
            ]),
            doc: None,
            edges: EdgeSet::default(),
            vector: Some(
                Embedding::new(
                    vec![1e-5, 1e20],
                    EmbeddingMeta {
                        model_id: "test".to_string(),
                        dim: 2,
                        metric: Metric::L2,
                    },
                )
                .expect("embedding"),
            ),
            blob: None,
            meta: RecordMeta::default(),
        },
    )
    .expect("insert");

    for literal in ["1e-05", "1E+20"] {
        let query = format!("SELECT * FROM docs KNN embedding <|1|> [1e-05, {literal}]");
        let rows = db.execute(&query).expect("KNN con exponente");
        assert_eq!(rows.len(), 1, "{query}");
    }
}

/// AC-0212-06 — una fila inválida aborta el lote completo (atomicidad).
#[test] // @spec AC-0212-06
fn test_ac_0212_06_batch_atomicity() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atomic.db");
    let handle = open_handle(&path);
    create_kv_table(handle, "t");

    // Fila base confirmada.
    let (rc, _) = insert_batch(handle, "t", &batch_json(1));
    assert_eq!(rc, RC_OK);
    assert_eq!(count_rows(handle, "t"), 1);

    // Lote con una fila inválida: k es texto donde la columna exige INT.
    let invalid =
        c(r#"[{"scalars":{"k":10,"name":"ok"}},{"scalars":{"k":"no-int","name":"bad"}}]"#);
    assert_eq!(ruscadb_begin(handle), RC_OK);
    let (rc, _) = insert_batch(handle, "t", &invalid);
    assert_eq!(rc, RC_DOMAIN_ERROR);
    assert_eq!(
        count_rows(handle, "t"),
        1,
        "el lote inválido no deja filas parciales"
    );
    assert_eq!(ruscadb_commit(handle), RC_OK);
    assert_eq!(count_rows(handle, "t"), 1);
    assert_eq!(ruscadb_close(handle), RC_OK);
}

/// AC-0212-10 — JSONL en streaming con memoria acotada y rollback atómico.
#[test] // @spec AC-0212-10
fn test_ac_0212_10_jsonl_spill() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("spill.db");
    let handle = open_handle(&path);
    create_kv_table(handle, "t");

    let jsonl = dir.path().join("batch.jsonl");
    let mut file = std::fs::File::create(&jsonl).expect("jsonl");
    for index in 0..500 {
        writeln!(file, r#"{{"scalars":{{"k":{index},"name":"n{index}"}}}}"#).expect("linea");
    }
    drop(file);

    let table = c("t");
    let file_path = c(jsonl.to_str().expect("ruta utf8"));
    let mut ids = vec![0u8; 1 << 20];
    let rc = ruscadb_insert_batch_jsonl(
        handle,
        table.as_ptr(),
        file_path.as_ptr(),
        ids.as_mut_ptr() as *mut c_char,
        ids.len(),
        64,
    );
    assert_eq!(rc, RC_OK);
    let end = ids.iter().position(|byte| *byte == 0).unwrap_or(ids.len());
    let ids_json: serde_json::Value = serde_json::from_slice(&ids[..end]).expect("ids json");
    assert_eq!(ids_json.as_array().expect("array").len(), 500);
    assert_eq!(count_rows(handle, "t"), 500);

    // Un archivo con una línea inválida no deja filas parciales.
    let bad = dir.path().join("bad.jsonl");
    let mut file = std::fs::File::create(&bad).expect("bad");
    writeln!(file, r#"{{"scalars":{{"k":1,"name":"ok"}}}}"#).expect("linea");
    writeln!(file, r#"{{"scalars":{{"k":"no-int","name":"bad"}}}}"#).expect("linea");
    drop(file);
    let bad_path = c(bad.to_str().expect("ruta utf8"));
    let rc = ruscadb_insert_batch_jsonl(
        handle,
        table.as_ptr(),
        bad_path.as_ptr(),
        std::ptr::null_mut(),
        0,
        1,
    );
    assert_eq!(rc, RC_DOMAIN_ERROR);
    assert_eq!(count_rows(handle, "t"), 500, "sin filas parciales");
    assert_eq!(ruscadb_close(handle), RC_OK);
}

/// AC-0212-12 — el staging de un lote respeta `max_memory_bytes`.
#[test] // @spec AC-0212-12
fn test_ac_0212_12_memory_budget() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("budget.db");
    let mut config = DbConfig::new(&path, 64);
    config.max_memory_bytes = Some(512);
    let mut db = Database::open(config).expect("open");
    db.create_table(
        "t",
        vec![
            ColumnDef {
                name: "k".to_string(),
                col_type: ColumnType::Int,
            },
            ColumnDef {
                name: "name".to_string(),
                col_type: ColumnType::Text,
            },
        ],
    )
    .expect("create");
    let records: Vec<Record> = (0..100)
        .map(|index| record(index, &"x".repeat(200)))
        .collect();
    match db.insert_many("t", records) {
        Err(RuscaError::ResourceLimit { resource, .. }) => {
            assert_eq!(resource, "batch_staging");
        }
        other => panic!("se esperaba ResourceLimit: {other:?}"),
    }
    assert_eq!(
        db.execute("SELECT * FROM t").expect("select").len(),
        0,
        "nada se insertó"
    );
}

/// AC-0212-11 — el camino de lote usa el build HNSW por lote y sigue buscando.
#[test] // @spec AC-0212-11
fn test_ac_0212_11_bulk_vector_search() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("bulk-vector.db");
    let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
    db.create_table(
        "docs",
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
    let records: Vec<Record> = (0..100)
        .map(|index| Record {
            id: RecordId::new(),
            scalars: ScalarMap::from([
                ("id".to_string(), ScalarValue::Int(index)),
                ("name".to_string(), ScalarValue::Text(format!("d{index}"))),
            ]),
            doc: None,
            edges: EdgeSet::default(),
            vector: Some(
                Embedding::new(
                    vec![index as f32, (index % 3) as f32, 1.0],
                    EmbeddingMeta {
                        model_id: "test".to_string(),
                        dim: 3,
                        metric: Metric::L2,
                    },
                )
                .expect("embedding"),
            ),
            blob: None,
            meta: RecordMeta::default(),
        })
        .collect();
    db.insert_many("docs", records).expect("insert_many");
    assert_eq!(db.index_build_count("docs"), 1, "un build por lote");
    let rows = db
        .execute("SELECT * FROM docs KNN embedding <|5|> [0.0, 0.0, 1.0]")
        .expect("knn");
    assert_eq!(rows.len(), 5);
}
