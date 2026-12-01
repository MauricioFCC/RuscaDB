//! SPEC-0212 — ingesta de `RecordBatch` de Apache Arrow.

#![cfg(feature = "arrow-columnar")]
#![allow(clippy::expect_used)]

use std::sync::Arc;

use arrow::array::{Float64Array, Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, RuscaError};

fn open(dir: &std::path::Path) -> Database {
    let mut db = Database::open(DbConfig::new(dir.join("arrow.db"), 64)).expect("open");
    db.create_table(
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
            ColumnDef {
                name: "score".to_string(),
                col_type: ColumnType::Float,
            },
        ],
    )
    .expect("create");
    db
}

fn batch(seed: i64) -> RecordBatch {
    let schema = Arc::new(Schema::new(vec![
        Field::new("id", DataType::Int64, false),
        Field::new("name", DataType::Utf8, true),
        Field::new("score", DataType::Float64, true),
    ]));
    RecordBatch::try_new(
        schema,
        vec![
            Arc::new(Int64Array::from(vec![seed, seed + 1])),
            Arc::new(StringArray::from(vec![Some("a"), None])),
            Arc::new(Float64Array::from(vec![1.5, 2.5])),
        ],
    )
    .expect("batch")
}

/// AC-0212-07 — un `RecordBatch` se inserta con un solo lote y preserva NULL.
#[test] // @spec AC-0212-07
fn test_ac_0212_07_arrow_ingest() {
    let dir = tempfile::tempdir().expect("dir");
    let mut db = open(dir.path());
    let ids = db.insert_arrow_batch("t", &batch(10)).expect("ingest");
    assert_eq!(ids.len(), 2);
    let rows = db.execute("SELECT * FROM t ORDER BY id").expect("select");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get("id"), Some(&ruscadb::ScalarValue::Int(10)));
    assert_eq!(
        rows[1].get("name"),
        Some(&ruscadb::ScalarValue::Null),
        "NULL de Arrow se preserva"
    );
    assert_eq!(
        rows[1].get("score"),
        Some(&ruscadb::ScalarValue::Float(2.5))
    );
}

/// AC-0212-13 — un stream IPC de Arrow se ingesta de forma atómica.
#[test] // @spec AC-0212-13
fn test_ac_0212_13_arrow_ipc_stream() {
    let dir = tempfile::tempdir().expect("dir");
    let mut db = open(dir.path());
    let batch = batch(20);
    let mut bytes = Vec::new();
    {
        let mut writer =
            arrow::ipc::writer::StreamWriter::try_new(&mut bytes, batch.schema().as_ref())
                .expect("writer");
        writer.write(&batch).expect("write");
        writer.finish().expect("finish");
    }
    let inserted = db.insert_arrow_ipc("t", &bytes).expect("ingest ipc");
    assert_eq!(inserted, 2);
    assert_eq!(
        db.execute("SELECT * FROM t").expect("select").len(),
        2,
        "ambas filas del batch"
    );
}

/// AC-0212-08 — una columna ausente o un tipo incompatible fallan con error.
#[test] // @spec AC-0212-08
fn test_ac_0212_08_arrow_type_errors() {
    let dir = tempfile::tempdir().expect("dir");
    let mut db = open(dir.path());
    let schema = Arc::new(Schema::new(vec![Field::new("id", DataType::Int64, false)]));
    let missing =
        RecordBatch::try_new(schema, vec![Arc::new(Int64Array::from(vec![1_i64]))]).expect("batch");
    assert!(matches!(
        db.insert_arrow_batch("t", &missing),
        Err(RuscaError::ColumnNotFound { .. })
    ));

    let schema = Arc::new(Schema::new(vec![
        Field::new("id", DataType::Utf8, false),
        Field::new("name", DataType::Utf8, false),
        Field::new("score", DataType::Float64, false),
    ]));
    let wrong = RecordBatch::try_new(
        schema,
        vec![
            Arc::new(StringArray::from(vec!["no-int"])),
            Arc::new(StringArray::from(vec!["x"])),
            Arc::new(Float64Array::from(vec![1.0])),
        ],
    )
    .expect("batch");
    assert!(matches!(
        db.insert_arrow_batch("t", &wrong),
        Err(RuscaError::TypeMismatch { .. })
    ));
}
