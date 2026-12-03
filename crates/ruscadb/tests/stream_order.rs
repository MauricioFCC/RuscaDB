//! Tests de aceptación de ORDER BY top-k en streaming (SPEC-0226).

#![allow(clippy::expect_used)]

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, ScalarMap, ScalarValue};

fn setup(rows: i64) -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("stream-order.data");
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

fn stream_ids(db: &mut Database, query: &str) -> Vec<i64> {
    let mut ids = Vec::new();
    db.execute_stream(query, |row| {
        match row.get("id") {
            Some(ScalarValue::Int(id)) => ids.push(*id),
            other => panic!("id inesperado: {other:?}"),
        }
        Ok(true)
    })
    .expect("stream");
    ids
}

#[test] // @spec AC-0226-01
fn test_ac_0226_01_stream_order_desc() {
    let (_dir, mut db) = setup(20);
    let ids = stream_ids(&mut db, "SELECT * FROM t ORDER BY id DESC LIMIT 5");
    assert_eq!(ids, vec![20, 19, 18, 17, 16]);
}

#[test] // @spec AC-0226-02
fn test_ac_0226_02_stream_order_offset() {
    let (_dir, mut db) = setup(20);
    let query = "SELECT * FROM t ORDER BY id DESC LIMIT 3 OFFSET 2";
    let streamed = stream_ids(&mut db, query);
    let expected = db.execute(query).expect("execute");
    let expected_ids: Vec<i64> = expected
        .iter()
        .filter_map(|row| match row.get("id") {
            Some(ScalarValue::Int(id)) => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, expected_ids);
}

#[test] // @spec AC-0226-03
fn test_ac_0226_03_stream_order_requires_limit() {
    let (_dir, mut db) = setup(3);
    let error = db
        .execute_stream("SELECT * FROM t ORDER BY id DESC", |_row| Ok(true))
        .expect_err("ORDER BY sin LIMIT debe rechazarse");
    assert!(error.to_string().contains("ORDER BY sin LIMIT"));
}
