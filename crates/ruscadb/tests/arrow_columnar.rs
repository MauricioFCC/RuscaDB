//! Tests de aceptación de la feature `arrow-columnar` (SPEC-0124).

#![cfg(feature = "arrow-columnar")]
#![allow(clippy::expect_used)]

use ruscadb::{
    ArrowColumnType, ArrowColumnarTable, ColumnDef, ColumnType, Database, DbConfig, RuscaError,
    ScalarMap, ScalarValue,
};

#[test] // @spec AC-0124-01
fn test_ac_0124_01_arrow_append_scan() {
    let mut table = ArrowColumnarTable::new(vec![
        ("id".to_string(), ArrowColumnType::Int64),
        ("name".to_string(), ArrowColumnType::Utf8),
    ]);
    table.append_row(vec!["1".to_string(), "alice".to_string()]);
    table.append_row(vec!["2".to_string(), "bob".to_string()]);
    assert_eq!(table.num_rows(), 2);
    table.flush();
    assert_eq!(table.num_batches(), 1);
    let scanned = table.scan();
    assert_eq!(scanned.len(), 2);
    assert_eq!(scanned[0], vec!["1", "alice"]);
}

fn projection_table() -> ArrowColumnarTable {
    let mut table = ArrowColumnarTable::new(vec![
        ("id".to_string(), ArrowColumnType::Int64),
        ("nombre".to_string(), ArrowColumnType::Utf8),
        ("valor".to_string(), ArrowColumnType::Float64),
    ]);
    table.append_row(vec![
        "1".to_string(),
        "alice".to_string(),
        "1.5".to_string(),
    ]);
    table.append_row(vec!["2".to_string(), "bob".to_string(), "2.5".to_string()]);
    table.append_row(vec![
        "3".to_string(),
        "carol".to_string(),
        "3.5".to_string(),
    ]);
    table.flush();
    table
}

/// AC-0254-01: project conserva filas, tipos y orden solicitado.
#[test]
// @spec AC-0254-01
fn test_ac_0254_01_project_preserves_order_types() {
    let table = projection_table();
    let projected = table.project(&["valor", "id"]).expect("project");
    assert_eq!(
        projected.schema(),
        vec![
            ("valor".to_string(), ArrowColumnType::Float64),
            ("id".to_string(), ArrowColumnType::Int64),
        ]
    );
    assert_eq!(
        projected.scan(),
        vec![
            vec!["1.5".to_string(), "1".to_string()],
            vec!["2.5".to_string(), "2".to_string()],
            vec!["3.5".to_string(), "3".to_string()],
        ]
    );
}

/// AC-0254-02: filter conserva las filas que cumplen y su orden relativo.
#[test]
// @spec AC-0254-02
fn test_ac_0254_02_filter_preserves_rows_order() {
    let table = projection_table();
    let filtered = table
        .filter("valor", &|value| value.parse::<f64>().unwrap_or(0.0) > 2.0)
        .expect("filter");
    assert_eq!(filtered.num_rows(), 2);
    assert_eq!(
        filtered.scan(),
        vec![
            vec!["2".to_string(), "bob".to_string(), "2.5".to_string()],
            vec!["3".to_string(), "carol".to_string(), "3.5".to_string()],
        ]
    );
    assert_eq!(table.num_rows(), 3, "la tabla original no se muta");
}

/// AC-0254-03: columna inexistente devuelve error tipado sin mutar la tabla.
#[test]
// @spec AC-0254-03
fn test_ac_0254_03_missing_column_typed_error() {
    let table = projection_table();
    let before = table.scan();
    let project_error = table.project(&["no_existe"]).expect_err("project missing");
    assert!(matches!(project_error, RuscaError::ColumnNotFound { .. }));
    let filter_error = table
        .filter("no_existe", &|_| true)
        .expect_err("filter missing");
    assert!(matches!(filter_error, RuscaError::ColumnNotFound { .. }));
    assert_eq!(table.scan(), before, "la tabla original queda intacta");
}

fn create_export_table(db: &mut Database, table: &str) {
    db.create_table(
        table,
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
            ColumnDef {
                name: "active".to_string(),
                col_type: ColumnType::Bool,
            },
        ],
    )
    .expect("create_table");
}

fn export_row(id: i64, name: &str, score: f64, active: bool) -> ScalarMap {
    ScalarMap::from([
        ("id".to_string(), ScalarValue::Int(id)),
        ("name".to_string(), ScalarValue::Text(name.to_string())),
        ("score".to_string(), ScalarValue::Float(score)),
        ("active".to_string(), ScalarValue::Bool(active)),
    ])
}

/// AC-0253-01: exportar a Arrow IPC y reimportar preserva filas y valores.
#[test]
// @spec AC-0253-01
fn test_ac_0253_01_export_import_roundtrip() {
    let dir = tempfile::tempdir().expect("dir");
    let mut db = Database::open(DbConfig::new(dir.path().join("exp.db"), 64)).expect("open");
    create_export_table(&mut db, "t");
    create_export_table(&mut db, "t2");
    db.insert("t", export_row(1, "uno", 1.5, true))
        .expect("insert");
    db.insert("t", export_row(2, "dos", 2.5, false))
        .expect("insert");
    let before = db
        .execute("SELECT * FROM t ORDER BY id")
        .expect("select before");
    let bytes = db.export_arrow_ipc("t").expect("export");
    assert!(!bytes.is_empty());
    let inserted = db.insert_arrow_ipc("t2", &bytes).expect("import");
    assert_eq!(inserted, 2);
    let after = db
        .execute("SELECT * FROM t2 ORDER BY id")
        .expect("select after");
    assert_eq!(before, after, "mismas filas y valores tras round-trip");
}

/// AC-0253-02: un batch Arrow insertado se reexporta con schema equivalente.
#[test]
// @spec AC-0253-02
fn test_ac_0253_02_export_batch_schema() {
    use arrow::array::{BooleanArray, Float64Array, Int64Array, StringArray};
    use arrow::datatypes::{DataType, Field, Schema};
    use arrow::ipc::reader::StreamReader;
    use arrow::record_batch::RecordBatch;
    use std::io::Cursor;
    use std::sync::Arc;

    let dir = tempfile::tempdir().expect("dir");
    let mut db = Database::open(DbConfig::new(dir.path().join("exp2.db"), 64)).expect("open");
    create_export_table(&mut db, "t");
    let schema = Arc::new(Schema::new(vec![
        Field::new("id", DataType::Int64, true),
        Field::new("name", DataType::Utf8, true),
        Field::new("score", DataType::Float64, true),
        Field::new("active", DataType::Boolean, true),
    ]));
    let batch = RecordBatch::try_new(
        schema,
        vec![
            Arc::new(Int64Array::from(vec![Some(7), Some(8)])),
            Arc::new(StringArray::from(vec![Some("a"), None])),
            Arc::new(Float64Array::from(vec![Some(1.25), Some(2.5)])),
            Arc::new(BooleanArray::from(vec![Some(true), Some(false)])),
        ],
    )
    .expect("batch");
    db.insert_arrow_batch("t", &batch).expect("insert batch");
    let bytes = db.export_arrow_ipc("t").expect("export");
    let reader = StreamReader::try_new(Cursor::new(bytes), None).expect("reader");
    let schema_read = reader.schema();
    let names: Vec<&str> = schema_read
        .fields()
        .iter()
        .map(|f| f.name().as_str())
        .collect();
    assert_eq!(names, vec!["id", "name", "score", "active"]);
    assert_eq!(schema_read.field(0).data_type(), &DataType::Int64);
    assert_eq!(schema_read.field(1).data_type(), &DataType::Utf8);
    assert_eq!(schema_read.field(2).data_type(), &DataType::Float64);
    assert_eq!(schema_read.field(3).data_type(), &DataType::Boolean);
    let batches: Vec<RecordBatch> = reader.map(|item| item.expect("batch")).collect();
    let rows: usize = batches.iter().map(|item| item.num_rows()).sum();
    assert_eq!(rows, 2);
}
