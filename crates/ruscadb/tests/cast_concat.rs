//! Tests de aceptación de CAST/CONCAT (SPEC-0225).

#![allow(clippy::expect_used)]

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, ScalarMap, ScalarValue};

fn setup() -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("cast.data");
    let mut db = Database::open(DbConfig::new(&path, 64)).expect("open");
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
        ],
    )
    .expect("create");
    for (id, name) in [(1, "uno"), (2, "dos")] {
        db.insert(
            "t",
            ScalarMap::from([
                ("id".to_string(), ScalarValue::Int(id)),
                ("name".to_string(), ScalarValue::Text(name.to_string())),
            ]),
        )
        .expect("insert");
    }
    (dir, db)
}

#[test] // @spec AC-0225-01
fn test_ac_0225_01_concat_cast_text() {
    let (_dir, mut db) = setup();
    let rows = db
        .execute("SELECT CONCAT(name, '-', CAST(id AS TEXT)) AS label FROM t")
        .expect("query");
    let labels: Vec<String> = rows
        .iter()
        .filter_map(|row| match row.get("label") {
            Some(ScalarValue::Text(text)) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, vec!["uno-1", "dos-2"]);
}

#[test] // @spec AC-0225-02
fn test_ac_0225_02_cast_filter() {
    let (_dir, mut db) = setup();
    let rows = db
        .execute("SELECT id FROM t WHERE CAST(id AS TEXT) = '2'")
        .expect("query");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("id"), Some(&ScalarValue::Int(2)));
}

#[test] // @spec AC-0225-03
fn test_ac_0225_03_cast_invalid() {
    let (_dir, mut db) = setup();
    let error = db
        .execute("SELECT CAST(name AS INT) FROM t")
        .expect_err("CAST inválido");
    assert!(error.to_string().contains("CAST"));
}
