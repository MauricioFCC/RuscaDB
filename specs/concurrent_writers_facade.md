---
id: SPEC-0231
feature: concurrent_writers_facade
status: proposed
maturity: placeholder
owner: txn-team
appetite_days: 21
boundaries:
  crates: [ruscadb-txn, ruscadb-wal, ruscadb]
  files:
    - crates/ruscadb/src/concurrent_txn.rs
    - crates/ruscadb/src/database.rs
    - crates/ruscadb-txn/src/mvcc.rs
    - crates/ruscadb/tests/concurrent_writers.rs
  out_of_scope: [multi-writer cross-proceso (SPEC-0232), replicacion, distributed]
fr:
  - { id: FR-0231-01, desc: "Database expone begin_concurrent/commit_concurrent con N writers intra-proceso sobre el mismo Database" }
  - { id: FR-0231-02, desc: "deteccion de conflictos por fila/clave al commit (RecordId + claves de indice), first-committer-wins con WriteConflict retryable" }
  - { id: FR-0231-03, desc: "group commit WAL serializa el orden de commit; el manifiesto publica last_committed_tx atomico y readers open_readonly ven snapshot consistente" }
  - { id: FR-0231-04, desc: "metricas conflicts_total/retries_total y superficie de reintento documentada en bindings" }
nf:
  - { id: NF-0231-01, desc: "throughput con c=8 writers >= 3x single-writer en workload sin contencion" }
  - { id: NF-0231-02, desc: "0 lost updates bajo contencion c=64; SSI opcional por transaccion" }
  - { id: NF-0231-03, desc: "sin cambios de formato persistido; compatibilidad con single-writer" }
acceptance_criteria:
  - id: AC-0231-01
    given: dos transacciones concurrentes que actualizan filas disjuntas
    when: ambas hacen commit
    then: ambas se confirman y el estado final es correcto
    test: test_ac_0231_01_disjoint_writers_commit
  - id: AC-0231-02
    given: dos transacciones concurrentes que escriben la misma fila
    when: ambas hacen commit
    then: exactamente una gana y la otra recibe WriteConflict retryable
    test: test_ac_0231_02_first_committer_wins
  - id: AC-0231-03
    given: un reader en solo lectura con snapshot previo
    when: los writers confirman
    then: el reader no observa cambios nuevos (snapshot isolation)
    test: test_ac_0231_03_reader_snapshot_isolation
  - id: AC-0231-04
    given: un crash tras confirmar tx1 y antes de publicar tx2
    when: se reabre la base
    then: tx1 es durable y tx2 no aparece
    test: test_ac_0231_04_crash_recovery_acked_only
exit_criteria:
  - cargo test -p ruscadb --test concurrent_writers
  - loom sobre el protocolo commit/snapshot
  - bench concurrent_writers c=1..64
---

# SPEC-0231 — Concurrencia multi-writer en la fachada (`BEGIN CONCURRENT`)

## Contexto

`specs/begin_concurrent.md` (SPEC-0131) implementa `ConcurrentTxnManager` y
detección de conflictos first-committer-wins a nivel de gestor, pero la
fachada `Database` sigue imponiendo el lock exclusivo single-writer de
SPEC-0076. Los writers concurrentes en un mismo proceso no tienen una
superficie pública que los cablee al WAL, al manifiesto ni a los snapshots
MVCC.

## Propuesta

- `Database::begin_concurrent() -> ConcurrentTx` y `commit_concurrent(tx)`.
- Write-set por transacción con `RecordId` y claves de índice; validación
  atómica al commit con `WriteConflict { key }` retryable.
- El commit encola en el group commit del WAL (SPEC-0081) y publica
  `last_committed_tx` de forma atómica en el manifiesto; los readers toman
  snapshot MVCC consistente (`execute_at`/cursor).
- API de reintentos con backoff acotado y contadores expuestos.

## Complejidad

- Detección de conflicto: O(tamaño write-set) por commit, esperado O(1) en
  workload sin contención.
- Memoria: O(transacciones activas × write-set); sin copia del heap.

## Invariantes

- Serializabilidad por snapshot: un reader fijo nunca ve escrituras
  posteriores a su snapshot.
- Commit durable WAL-first: ningún ack antes del fsync del grupo.
- Un conflicto nunca deja el estado parcial: rollback de write-set y páginas
  sucias.

## Riesgos

- Interacción con pager/checkpoint: el horizonte MVCC evita reclamar páginas
  visibles por snapshots activos (SPEC-0195/0196).
- Fase multi-proceso (shared-memory WAL index) queda en SPEC-0232.
