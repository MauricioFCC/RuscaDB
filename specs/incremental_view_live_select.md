---
id: SPEC-0244
feature: incremental_view_live_select
status: proposed
maturity: placeholder
owner: query-team
appetite_days: 26
boundaries:
  crates: [ruscadb-query, ruscadb, ruscadb-txn]
  files:
    - crates/ruscadb/src/executor/
    - crates/ruscadb/src/materialized_view.rs
    - crates/ruscadb/tests/ivm_live_select.rs
  out_of_scope: [distributed, streaming entre nodos, SQL:2023 STANDARD]
fr:
  - { id: FR-0244-01, desc: "vistas incrementales (DBSP-lite) para materialized views y continuous aggregates con deltas O(cambio), no refresh completo" }
  - { id: FR-0244-02, desc: "LIVE SELECT: suscripcion a cambios por tabla/filtro con entrega ordenada por LSN y backpressure acotado" }
  - { id: FR-0244-03, desc: "persistencia/recuperacion del estado incremental y coherencia con snapshots MVCC" }
nf:
  - { id: NF-0244-01, desc: "latencia de actualizacion O(delta) y memoria acotada por vista; sin releer toda la tabla" }
  - { id: NF-0244-02, desc: "resultado de vista incremental identico al refresh completo (oraculo)" }
acceptance_criteria:
  - id: AC-0244-01
    given: una vista materializada con agregados y una base con datos
    when: se aplican inserts/updates/deletes
    then: la vista refleja exactamente el resultado de re-ejecutar la query
    test: test_ac_0244_01_materialized_view_incremental_equivalence
  - id: AC-0244-02
    given: un suscriptor LIVE SELECT con filtro
    when: ocurren cambios relevantes e irrelevantes
    then: solo recibe los relevantes en orden de LSN y con backpressure
    test: test_ac_0244_02_live_select_filtered_ordered
  - id: AC-0244-03
    given: un crash tras commit con delta pendiente
    when: se reabre la base
    then: la vista y el estado incremental se recuperan consistentes
    test: test_ac_0244_03_crash_recovers_incremental_state
exit_criteria:
  - cargo test -p ruscadb --test ivm_live_select
  - proptest de equivalencia IVM vs refresh
  - cargo xtask trace / contract / audit
---

# SPEC-0244 — Vistas incrementales (DBSP-lite) y LIVE SELECT

## Contexto

`SPEC-0149` (materialized_views) hace refresh manual y `SPEC-0145`
(continuous aggregates) no persiste ni refresca automáticamente; `LIVE SELECT`
está declarado fuera de alcance en varias specs y el roadmap. El audit M15
propone IVM incremental inspirado en DBSP/Feldera y LIVE SELECT.

## Propuesta

- Motor de deltas (Z-set) para operadores select/filter/project/join/group
  sobre cambios derivados del WAL/commit: actualización O(delta).
- Persistencia del estado incremental por vista en un formato versionado y
  recuperación idempotente.
- Suscripciones LIVE SELECT con filtro, cola acotada por suscriptor y
  entrega ordenada por LSN; el suscriptor lento se desconecta o recibe error.

## Complejidad

- Actualización de vista: O(tamaño delta × operadores); sin releer la tabla.
- Espacio: O(estado de la vista) persistido con checkpoints.

## Riesgos

- Correctitud de operadores con negativos (deletes) y NULLs: propiedad de
  equivalencia exhaustiva contra refresh completo.
- Interacción con MVCC y rollback: solo commits confirmados generan deltas.
