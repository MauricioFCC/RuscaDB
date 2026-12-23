---
id: SPEC-0259
feature: store_sync
status: implemented
maturity: real
owner: storage-team
appetite_days: 6
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/sync.rs
    - crates/ruscadb/src/crdt_sync_real.rs
    - crates/ruscadb/tests/crdt_sync.rs
  out_of_scope:
    - replicacion de red en tiempo real
    - consenso Raft
    - multi-master sin conflictos
    - formato WAL nuevo
fr:
  - { id: FR-0259-01, desc: "Database exporta e importa deltas de filas con reloj vectorial y resolucion LWW determinista" }
nf:
  - { id: NF-0259-01, desc: "single-instance sin cambios; delta acotado por checkpoint; sin dependencias nuevas" }
acceptance_criteria:
  - id: AC-0259-01
    given: dos instancias con el mismo esquema y filas divergentes
    when: se exportan deltas desde cada una y se importan en la otra
    then: "ambas convergen al mismo estado con la regla LWW documentada"
    test: test_ac_0259_01_divergent_instances_converge
  - id: AC-0259-02
    given: un delta exportado dos veces o importado repetidamente
    when: se aplica en la instancia destino
    then: "el resultado es idempotente y el vector clock no retrocede"
    test: test_ac_0259_02_apply_idempotent_clock_monotonic
  - id: AC-0259-03
    given: una fila borrada en una instancia y actualizada en otra con timestamp posterior
    when: se importan ambos deltas
    then: "el conflicto se resuelve de forma documentada y auditable sin perder otras filas"
    test: test_ac_0259_03_delete_update_conflict_resolved
exit_criteria:
  - cargo test -p ruscadb --test crdt_sync
  - cargo test -p ruscadb --lib sync
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0259 — Replicacion de estado del store por deltas CRDT

## Outcome medible

`Database` puede exportar un delta serializable de filas/tablas desde un
checkpoint y aplicarlo en otra instancia con merge conmutativo, asociativo e
idempotente respaldado por `CrdtSyncReal`, manteniendo intacto el modo
single-instance.

## Contexto (peticion de Misellium-Edge-AI)

Misellium-Edge-AI (`docs/specs/rusca-sync-replication.md`, 0055) ya federa
lecciones y usa `SyncProtocol`/`CrdtSyncReal`, pero necesita replicar tambien
el store entre instancias por firma. RuscaDB tiene el protocolo de checkpoint
(`crates/ruscadb/src/sync.rs`) y el CRDT (`crates/ruscadb/src/crdt_sync_real.rs`);
falta el delta a nivel de filas de `Database` y su apply.

## Propuesta

- Anadir `export_sync_delta(since_checkpoint) -> Result<SyncDelta, RuscaError>` y `apply_sync_delta(&SyncDelta) -> Result<SyncReport, RuscaError>` aditivos en la fachada.
- Cada entrada de delta lleva identidad de fila, version/vector clock y operacion (put/delete); el merge usa `CrdtSyncReal` o la regla LWW existente con desempate determinista.
- El apply valida todo el delta antes de mutar y usa una transaccion/WAL existente para durabilidad; un delta invalido no deja filas parciales.
- Documentar la resolucion de conflictos y el limite de que no sustituye a un consenso multi-master online.

## Riesgos y mitigacion

- Deltas grandes pueden exceder memoria; acotar por checkpoint o chunks y medir N/2N/4N con test de streaming/limite.
- La resolucion LWW puede perder una actualizacion concurrente; documentar semantica y auditar el conflicto.

## Rollback

Revertir export/apply del delta; el WAL y la API single-instance no cambian.
