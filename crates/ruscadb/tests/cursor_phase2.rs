//! Tests de aceptación de cursores reanudables fase 2 (SPEC-0222).

#![allow(clippy::expect_used)]

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, Row, ScalarMap, ScalarValue};

fn setup(rows: i64) -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("cursor2.data");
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
    for id in 1..=rows {
        db.insert(
            "t",
            ScalarMap::from([
                ("id".to_string(), ScalarValue::Int(id)),
                ("name".to_string(), ScalarValue::Text(format!("row-{id}"))),
            ]),
        )
        .expect("insert");
    }
    (dir, db)
}

fn ids(rows: &[Row]) -> Vec<i64> {
    rows.iter()
        .map(|row| match row.get("id") {
            Some(ScalarValue::Int(id)) => *id,
            other => panic!("id inesperado: {other:?}"),
        })
        .collect()
}

#[test] // @spec AC-0222-01
fn test_ac_0222_01_cursor_phase2_batches() {
    let (_dir, mut db) = setup(5);
    let mut cursor = db.cursor("SELECT * FROM t").expect("cursor");
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.extend(ids(&cursor.fetch(&mut db, 2).expect("fetch")));
    }
    assert_eq!(seen, vec![1, 2, 3, 4, 5]);
    assert!(cursor.is_finished());
    assert!(cursor.fetch(&mut db, 2).expect("empty").is_empty());
}

#[test] // @spec AC-0222-02
fn test_ac_0222_02_cursor_phase2_offset_limit() {
    let (_dir, mut db) = setup(10);
    let mut cursor = db
        .cursor("SELECT * FROM t LIMIT 3 OFFSET 2")
        .expect("cursor");
    let mut seen = Vec::new();
    loop {
        let batch = cursor.fetch(&mut db, 1).expect("fetch");
        if batch.is_empty() {
            break;
        }
        seen.extend(ids(&batch));
    }
    assert_eq!(seen, vec![3, 4, 5]);
    assert!(cursor.is_finished());
}

#[test] // @spec AC-0222-03
fn test_ac_0222_03_cursor_phase2_snapshot() {
    let (_dir, mut db) = setup(4);
    let mut cursor = db.cursor("SELECT * FROM t").expect("cursor");
    assert_eq!(ids(&cursor.fetch(&mut db, 2).expect("first")), vec![1, 2]);
    db.insert(
        "t",
        ScalarMap::from([
            ("id".to_string(), ScalarValue::Int(5)),
            ("name".to_string(), ScalarValue::Text("late".to_string())),
        ]),
    )
    .expect("insert");
    let rest = cursor.fetch(&mut db, 10).expect("rest");
    assert_eq!(ids(&rest), vec![3, 4]);
    assert!(cursor.is_finished());
}
