//! Tests de aceptación de spill RIGHT/FULL (SPEC-0223).

#![allow(clippy::expect_used)]

use std::path::Path;

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, ScalarMap, ScalarValue, canonical_rows};

fn column(name: &str) -> ColumnDef {
    ColumnDef {
        name: name.to_string(),
        col_type: if name == "name" {
            ColumnType::Text
        } else {
            ColumnType::Int
        },
    }
}

fn row(id: i64, key: i64, name: &str) -> ScalarMap {
    ScalarMap::from([
        ("id".to_string(), ScalarValue::Int(id)),
        ("k".to_string(), ScalarValue::Int(key)),
        ("name".to_string(), ScalarValue::Text(name.to_string())),
    ])
}

fn setup(path: &Path, budget: Option<usize>, spill: &Path) -> Database {
    let mut config = DbConfig::new(path, 64);
    config.max_memory_bytes = budget;
    config.spill_dir = Some(spill.to_path_buf());
    let mut db = Database::open(config).expect("open");
    for table in ["a", "b"] {
        db.create_table(table, vec![column("id"), column("k"), column("name")])
            .expect("create");
    }
    for (id, key) in [(1, 1), (2, 2), (3, 3)] {
        db.insert("a", row(id, key, "a")).expect("a");
    }
    for (id, key) in [(10, 1), (11, 2), (12, 2), (13, 9)] {
        db.insert("b", row(id, key, "b")).expect("b");
    }
    db
}

fn run(db: &mut Database, query: &str) -> (usize, String) {
    let rows = db.execute(query).expect("query");
    (rows.len(), canonical_rows(&rows).expect("canonical"))
}

#[test] // @spec AC-0223-01
fn test_ac_0223_01_right_spill() {
    let dir = tempfile::tempdir().expect("dir");
    let spill = dir.path().join("spill");
    std::fs::create_dir_all(&spill).expect("spill");
    let mut memory = setup(&dir.path().join("r-mem.data"), None, &spill);
    let mut spilled = setup(&dir.path().join("r-spill.data"), Some(512), &spill);
    let query = "SELECT * FROM a RIGHT JOIN b ON a.k = b.k";
    assert_eq!(run(&mut spilled, query), run(&mut memory, query));
    let rows = spilled.execute(query).expect("right");
    assert!(
        rows.iter()
            .any(|row| row.get("a.id") == Some(&ScalarValue::Null))
    );
}

#[test] // @spec AC-0223-02
fn test_ac_0223_02_full_spill() {
    let dir = tempfile::tempdir().expect("dir");
    let spill = dir.path().join("spill");
    std::fs::create_dir_all(&spill).expect("spill");
    let mut memory = setup(&dir.path().join("f-mem.data"), None, &spill);
    let mut spilled = setup(&dir.path().join("f-spill.data"), Some(512), &spill);
    let query = "SELECT * FROM a FULL JOIN b ON a.k = b.k";
    assert_eq!(run(&mut spilled, query), run(&mut memory, query));
    let rows = spilled.execute(query).expect("full");
    assert!(
        rows.iter()
            .any(|row| row.get("a.id") == Some(&ScalarValue::Null))
    );
    assert!(
        rows.iter()
            .any(|row| row.get("b.id") == Some(&ScalarValue::Null))
    );
}

#[test] // @spec AC-0223-03
fn test_ac_0223_03_right_skew() {
    let dir = tempfile::tempdir().expect("dir");
    let spill = dir.path().join("spill");
    std::fs::create_dir_all(&spill).expect("spill");
    let mut memory = setup(&dir.path().join("s-mem.data"), None, &spill);
    let mut spilled = setup(&dir.path().join("s-spill.data"), Some(512), &spill);
    for id in 100..140 {
        for db in [&mut memory, &mut spilled] {
            db.insert("a", row(id, 7, "skew-a")).expect("a");
            db.insert("b", row(id + 1000, 7, "skew-b")).expect("b");
        }
    }
    let query = "SELECT * FROM a RIGHT JOIN b ON a.k = b.k LIMIT 5000";
    assert_eq!(run(&mut spilled, query), run(&mut memory, query));
    let rows = spilled.execute(query).expect("right skew");
    assert!(rows.len() >= 40 * 40);
}
