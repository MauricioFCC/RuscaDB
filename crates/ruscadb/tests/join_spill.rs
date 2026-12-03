//! Tests de aceptación de spill de hash join (SPEC-0218).

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, ScalarMap, ScalarValue, canonical_rows};

fn column(name: &str, col_type: ColumnType) -> ColumnDef {
    ColumnDef {
        name: name.to_string(),
        col_type,
    }
}

fn row(id: i64, key: i64, name: &str) -> ScalarMap {
    ScalarMap::from([
        ("id".to_string(), ScalarValue::Int(id)),
        ("k".to_string(), ScalarValue::Int(key)),
        ("name".to_string(), ScalarValue::Text(name.to_string())),
    ])
}

fn config(path: &Path, budget: Option<usize>, spill: &Path) -> DbConfig {
    let mut config = DbConfig::new(path, 64);
    config.max_memory_bytes = budget;
    config.spill_dir = Some(spill.to_path_buf());
    config
}

fn setup(path: &Path, budget: Option<usize>, spill: &Path) -> Database {
    let mut db = Database::open(config(path, budget, spill)).expect("open");
    for table in ["a", "b"] {
        db.create_table(
            table,
            vec![
                column("id", ColumnType::Int),
                column("k", ColumnType::Int),
                column("name", ColumnType::Text),
            ],
        )
        .expect("create");
    }
    for (id, key) in [(1, 1), (2, 2), (3, 3), (4, 99)] {
        db.insert("a", row(id, key, &format!("a{id}")))
            .expect("insert a");
    }
    for (id, key) in [(10, 1), (11, 2), (12, 2)] {
        db.insert("b", row(id, key, &format!("b{id}")))
            .expect("insert b");
    }
    db
}

fn ordered(db: &mut Database, query: &str) -> (usize, String) {
    let rows = db.execute(query).expect("query");
    (rows.len(), canonical_rows(&rows).expect("canonical"))
}

#[test] // @spec AC-0218-01
fn test_ac_0218_01_spill_equivalence() {
    let dir = tempfile::tempdir().expect("dir");
    let spill = dir.path().join("spill-memory");
    let memory = dir.path().join("memory.data");
    let spilled = dir.path().join("spilled.data");
    let mut memory_db = setup(&memory, None, &spill);
    std::fs::create_dir_all(&spill).expect("spill dir");
    let mut spill_db = setup(&spilled, Some(512), &spill);
    for query in [
        "SELECT * FROM a JOIN b ON a.k = b.k",
        "SELECT a.id, b.name FROM a JOIN b ON a.k = b.k",
    ] {
        let expected = ordered(&mut memory_db, query);
        let got = ordered(&mut spill_db, query);
        assert_eq!(got, expected, "spill difiere en: {query}");
    }
}

#[test] // @spec AC-0218-02
fn test_ac_0218_02_spill_cleanup() {
    let dir = tempfile::tempdir().expect("dir");
    let spill = dir.path().join("not-a-dir");
    std::fs::write(&spill, b"archivo, no directorio").expect("file");
    let mut db = setup(&dir.path().join("cleanup.data"), Some(512), &spill);
    let error = db
        .execute("SELECT * FROM a JOIN b ON a.k = b.k")
        .expect_err("el spill debe fallar sin directorio");
    assert!(!error.to_string().is_empty());
    // La base sigue operativa y no quedó un temporal a medias.
    let rows = db.execute("SELECT * FROM a").expect("base operativa");
    assert_eq!(rows.len(), 4);
    let leftovers: Vec<PathBuf> = std::fs::read_dir(dir.path())
        .expect("read")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("ruscadb-join-"))
        })
        .collect();
    assert!(leftovers.is_empty(), "temporales: {leftovers:?}");
}

#[test] // @spec AC-0218-03
fn test_ac_0218_03_spill_outer_join() {
    let dir = tempfile::tempdir().expect("dir");
    let spill = dir.path().join("spill-left");
    std::fs::create_dir_all(&spill).expect("spill dir");
    let mut memory_db = setup(&dir.path().join("left-memory.data"), None, &spill);
    let mut spill_db = setup(&dir.path().join("left-spill.data"), Some(512), &spill);
    let query = "SELECT * FROM a LEFT JOIN b ON a.k = b.k";
    assert_eq!(
        ordered(&mut spill_db, query),
        ordered(&mut memory_db, query)
    );
    let rows = spill_db.execute(query).expect("left");
    assert_eq!(rows.len(), 5);
    assert!(
        rows.iter()
            .any(|row| row.get("b.id") == Some(&ScalarValue::Null))
    );
}

#[test] // @spec AC-0218-04
fn test_ac_0218_04_spill_skew() {
    let dir = tempfile::tempdir().expect("dir");
    let spill = dir.path().join("spill-skew");
    std::fs::create_dir_all(&spill).expect("spill dir");
    let path = dir.path().join("skew.data");
    let mut memory = setup(&dir.path().join("skew-memory.data"), None, &spill);
    let mut db = setup(&path, Some(512), &spill);
    for id in 100..160 {
        for target in [&mut memory, &mut db] {
            target.insert("a", row(id, 7, "skew-a")).expect("a");
            target.insert("b", row(id + 1000, 7, "skew-b")).expect("b");
        }
    }
    let query = "SELECT * FROM a JOIN b ON a.k = b.k LIMIT 5000";
    let expected_rows = memory.execute(query).expect("memory");
    let rows = db.execute(query).expect("skew");
    assert_eq!(
        canonical_rows(&rows).expect("canonical"),
        canonical_rows(&expected_rows).expect("canonical"),
        "spill skew difiere del or?culo"
    );
    assert_eq!(rows.len(), 3 + 60 * 60, "skew pierde o duplica filas");
    assert!(
        rows.iter()
            .any(|row| row.get("a.id") == Some(&ScalarValue::Int(100)))
    );
}
