#![allow(missing_docs)]
#![allow(clippy::expect_used)]
#![cfg(feature = "crdt-sync")]
use ruscadb::CrdtSyncReal;

#[test] // @spec AC-0179-01
fn test_ac_0179_01_merge() {
    let mut left = CrdtSyncReal::with_actor("a");
    let mut right = CrdtSyncReal::with_actor("b");
    left.set(3);
    right.set(5);
    left.merge(&right);
    right.merge(&left);
    assert_eq!(left.value(), Some(5));
    assert_eq!(left.value(), right.value());
}

#[test] // @spec AC-0179-02
fn test_ac_0179_02_delta() {
    let mut replica = CrdtSyncReal::new();
    replica.set(1);
    assert_eq!(replica.delta(), 1);
    let mut remote = CrdtSyncReal::with_actor("r");
    remote.set(2);
    replica.merge(&remote);
    assert_eq!(replica.delta(), 1);
    assert_eq!(replica.vector_clock().len(), 2);
}

use std::collections::BTreeMap;

use ruscadb::{
    ColumnDef, ColumnType, Database, DbConfig, ScalarMap, ScalarValue, SyncDelta, SyncEntry,
    SyncVersion,
};

fn create_sync_table(db: &mut Database) {
    db.create_table(
        "items",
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
    .expect("create_table");
}

fn sync_row(id: i64, name: &str) -> ScalarMap {
    ScalarMap::from([
        ("id".to_string(), ScalarValue::Int(id)),
        ("name".to_string(), ScalarValue::Text(name.to_string())),
    ])
}

fn sync_state(db: &mut Database) -> BTreeMap<i64, String> {
    let rows = db.execute("SELECT * FROM items").expect("select");
    let mut state = BTreeMap::new();
    for row in rows {
        let id = match row.get("id") {
            Some(ScalarValue::Int(value)) => *value,
            other => panic!("id inesperado: {other:?}"),
        };
        let name = match row.get("name") {
            Some(ScalarValue::Text(value)) => value.clone(),
            other => panic!("name inesperado: {other:?}"),
        };
        state.insert(id, name);
    }
    state
}

/// AC-0259-01: dos instancias divergentes convergen tras intercambiar deltas
/// con regla LWW `(counter, actor)`.
#[test]
// @spec AC-0259-01
fn test_ac_0259_01_divergent_instances_converge() {
    let dir = tempfile::tempdir().expect("dir");
    let mut left = Database::open(DbConfig::new(dir.path().join("left.db"), 64)).expect("open l");
    let mut right = Database::open(DbConfig::new(dir.path().join("right.db"), 64)).expect("open r");
    create_sync_table(&mut left);
    create_sync_table(&mut right);
    left.insert("items", sync_row(1, "solo-left"))
        .expect("insert l1");
    left.insert("items", sync_row(3, "conflict-left"))
        .expect("insert l3");
    right
        .insert("items", sync_row(2, "solo-right"))
        .expect("insert r2");
    right
        .insert("items", sync_row(3, "conflict-right"))
        .expect("insert r3");

    let delta_left = left.export_sync_delta(0).expect("export l");
    let delta_right = right.export_sync_delta(0).expect("export r");
    assert!(!delta_left.entries.is_empty());
    assert!(!delta_right.entries.is_empty());
    let report_left = left.apply_sync_delta(&delta_right).expect("apply r->l");
    let report_right = right.apply_sync_delta(&delta_left).expect("apply l->r");
    assert!(report_left.applied >= 1);
    assert!(report_right.applied >= 1);
    assert!(
        report_left.vector_clock.contains_key(&delta_right.actor)
            && report_right.vector_clock.contains_key(&delta_left.actor),
        "cada reloj vectorial observa al otro actor"
    );
    let state_left = sync_state(&mut left);
    let state_right = sync_state(&mut right);
    assert_eq!(state_left, state_right, "ambas instancias convergen");
    assert_eq!(state_left.len(), 3, "no se pierden filas");
    assert_eq!(state_left.get(&1).map(String::as_str), Some("solo-left"));
    assert_eq!(state_left.get(&2).map(String::as_str), Some("solo-right"));
    let left_three = delta_left
        .entries
        .iter()
        .find(|entry| entry.table == "items" && entry.key == "3")
        .expect("entrada 3 izq");
    let right_three = delta_right
        .entries
        .iter()
        .find(|entry| entry.table == "items" && entry.key == "3")
        .expect("entrada 3 der");
    let expected = if (left_three.version.counter, &left_three.version.actor)
        > (right_three.version.counter, &right_three.version.actor)
    {
        "conflict-left"
    } else {
        "conflict-right"
    };
    assert_eq!(state_left.get(&3).map(String::as_str), Some(expected));
}

/// AC-0259-02: aplicar un delta repetido es idempotente y el reloj vectorial
/// nunca retrocede.
#[test]
// @spec AC-0259-02
fn test_ac_0259_02_apply_idempotent_clock_monotonic() {
    let dir = tempfile::tempdir().expect("dir");
    let mut source = Database::open(DbConfig::new(dir.path().join("src.db"), 64)).expect("open s");
    let mut target = Database::open(DbConfig::new(dir.path().join("dst.db"), 64)).expect("open t");
    create_sync_table(&mut source);
    create_sync_table(&mut target);
    source.insert("items", sync_row(1, "uno")).expect("insert");
    let first_delta = source.export_sync_delta(0).expect("export 1");
    let second_delta = source.export_sync_delta(0).expect("export 2");
    assert_eq!(
        first_delta.entries, second_delta.entries,
        "exportar dos veces sin cambios repite las mismas entradas"
    );
    let report_first = target.apply_sync_delta(&first_delta).expect("apply 1");
    assert_eq!(report_first.applied, 1);
    assert_eq!(report_first.skipped, 0);
    let clock = report_first.vector_clock.clone();
    let report_second = target.apply_sync_delta(&second_delta).expect("apply 2");
    assert_eq!(report_second.applied, 0, "segunda aplicacion no muta");
    assert_eq!(report_second.skipped, 1, "entrada duplicada se omite");
    assert_eq!(report_second.conflicts, 0, "misma version no es conflicto");
    assert_eq!(report_second.vector_clock, clock, "el reloj no retrocede");
    assert_eq!(sync_state(&mut target).len(), 1);

    let stale = SyncDelta {
        actor: "stale".to_string(),
        checkpoint: 0,
        entries: vec![SyncEntry {
            table: "items".to_string(),
            key_column: "id".to_string(),
            key: "1".to_string(),
            value: Some(sync_row(1, "viejo")),
            version: SyncVersion {
                counter: 0,
                actor: "stale".to_string(),
                clock: BTreeMap::new(),
            },
        }],
    };
    let report_stale = target.apply_sync_delta(&stale).expect("apply stale");
    assert_eq!(report_stale.applied, 0);
    assert_eq!(report_stale.skipped, 1);
    assert_eq!(
        report_stale.vector_clock, clock,
        "delta viejo no baja el reloj"
    );
    assert_eq!(
        sync_state(&mut target).get(&1).map(String::as_str),
        Some("uno")
    );
}

/// AC-0259-03: borrado en una instancia vs actualizacion posterior en otra se
/// resuelve por LWW auditable sin perder otras filas.
#[test]
// @spec AC-0259-03
fn test_ac_0259_03_delete_update_conflict_resolved() {
    let dir = tempfile::tempdir().expect("dir");
    let mut deleter = Database::open(DbConfig::new(dir.path().join("del.db"), 64)).expect("open d");
    let mut updater = Database::open(DbConfig::new(dir.path().join("upd.db"), 64)).expect("open u");
    create_sync_table(&mut deleter);
    create_sync_table(&mut updater);
    deleter
        .insert("items", sync_row(1, "base"))
        .expect("insert 1");
    deleter
        .insert("items", sync_row(2, "intacta"))
        .expect("insert 2");
    let base = deleter.export_sync_delta(0).expect("base delta");
    updater.apply_sync_delta(&base).expect("base apply");

    deleter
        .execute("DELETE FROM items WHERE id = 1")
        .expect("delete");
    deleter
        .insert("items", sync_row(3, "extra"))
        .expect("insert extra");
    let delete_delta = deleter.export_sync_delta(0).expect("delete delta");
    std::thread::sleep(std::time::Duration::from_millis(2));
    updater
        .execute("UPDATE items SET name = 'posterior' WHERE id = 1")
        .expect("update");
    let update_delta = updater.export_sync_delta(0).expect("update delta");

    let report_deleter = deleter
        .apply_sync_delta(&update_delta)
        .expect("apply update");
    let report_updater = updater
        .apply_sync_delta(&delete_delta)
        .expect("apply delete");
    let state_deleter = sync_state(&mut deleter);
    let state_updater = sync_state(&mut updater);
    assert_eq!(state_deleter, state_updater, "convergen tras el conflicto");
    assert_eq!(
        state_deleter.get(&1).map(String::as_str),
        Some("posterior"),
        "el update posterior gana al tombstone"
    );
    assert_eq!(
        state_deleter.get(&2).map(String::as_str),
        Some("intacta"),
        "no se pierden otras filas"
    );
    assert_eq!(
        state_deleter.get(&3).map(String::as_str),
        Some("extra"),
        "la fila nueva del deleter se replica"
    );
    assert!(
        report_deleter.conflicts >= 1 && report_updater.conflicts >= 1,
        "el conflicto debe ser auditable en ambos reportes: {report_deleter:?} {report_updater:?}"
    );
}
