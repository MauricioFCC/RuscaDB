//! Tests de aceptación de cursores reanudables (SPEC-0217).

#![allow(clippy::expect_used)]

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, Row, ScalarMap, ScalarValue};

fn open_db(tag: &str) -> (tempfile::TempDir, Database) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join(format!("{tag}.db"));
    let db = Database::open(DbConfig::new(&path, 64)).expect("open");
    (dir, db)
}

fn setup(db: &mut Database, rows: i64) {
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
}

fn ids(rows: &[Row]) -> Vec<i64> {
    rows.iter()
        .map(|row| match row.get("id") {
            Some(ScalarValue::Int(id)) => *id,
            other => panic!("id inesperado: {other:?}"),
        })
        .collect()
}

#[test] // @spec AC-0217-01
fn test_ac_0217_01_cursor_fetch() {
    let (_dir, mut db) = open_db("cursor_fetch");
    setup(&mut db, 5);
    let mut cursor = db.cursor("SELECT * FROM t WHERE id > 0").expect("cursor");

    let first = cursor.fetch(&mut db, 2).expect("fetch 1");
    assert_eq!(ids(&first), vec![1, 2]);
    let second = cursor.fetch(&mut db, 2).expect("fetch 2");
    assert_eq!(ids(&second), vec![3, 4]);
    let third = cursor.fetch(&mut db, 2).expect("fetch 3");
    assert_eq!(ids(&third), vec![5]);
    let empty = cursor.fetch(&mut db, 2).expect("fetch 4");
    assert!(empty.is_empty());
    assert!(cursor.is_finished());
    assert_eq!(cursor.position(), 5);
}

#[test] // @spec AC-0217-02
fn test_ac_0217_02_cursor_snapshot() {
    let (_dir, mut db) = open_db("cursor_snapshot");
    setup(&mut db, 3);
    let mut cursor = db.cursor("SELECT * FROM t").expect("cursor");
    let first = cursor.fetch(&mut db, 2).expect("fetch 1");
    assert_eq!(ids(&first), vec![1, 2]);

    db.insert(
        "t",
        ScalarMap::from([
            ("id".to_string(), ScalarValue::Int(4)),
            ("name".to_string(), ScalarValue::Text("late".to_string())),
        ]),
    )
    .expect("insert posterior");

    let rest = cursor.fetch(&mut db, 10).expect("fetch 2");
    assert_eq!(
        ids(&rest),
        vec![3],
        "el cursor no ve escrituras posteriores"
    );
    assert!(cursor.is_finished());
    assert!(cursor.fetch(&mut db, 10).expect("fetch 3").is_empty());
}

#[test] // @spec AC-0217-03
fn test_ac_0217_03_cursor_limit_offset_budget() {
    let (_dir, mut db) = open_db("cursor_limits");
    setup(&mut db, 10);
    let mut cursor = db
        .cursor("SELECT * FROM t LIMIT 3 OFFSET 2")
        .expect("cursor");
    let rows = cursor.fetch(&mut db, 100).expect("fetch");
    assert_eq!(ids(&rows), vec![3, 4, 5]);
    assert_eq!(cursor.limit(), 3);
    assert!(cursor.is_finished());

    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("cursor_budget.db");
    let mut config = DbConfig::new(&path, 64);
    config.max_result_rows = Some(2);
    let mut budget_db = Database::open(config).expect("open budget");
    setup(&mut budget_db, 10);
    let mut capped = budget_db.cursor("SELECT * FROM t").expect("cursor capped");
    let rows = capped.fetch(&mut budget_db, 100).expect("fetch capped");
    assert_eq!(ids(&rows), vec![1, 2]);
    assert_eq!(capped.limit(), 2);
    assert!(capped.is_finished());
}
