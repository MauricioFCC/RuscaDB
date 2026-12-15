---
id: SPEC-0243
feature: cdc_embedded_replica
status: proposed
maturity: placeholder
owner: sync-team
appetite_days: 22
boundaries:
  crates: [ruscadb-wal, ruscadb, ruscadb-txn]
  files:
    - crates/ruscadb-wal/src/
    - crates/ruscadb/src/sync.rs
    - crates/ruscadb/tests/cdc_replica.rs
  out_of_scope: [clustering, sharding, replicacion remota gestionada, red por defecto]
fr:
  - { id: FR-0243-01, desc: "stream CDC sobre el WAL con frames ordenados por LSN, checkpoint de consumidor y filtros por tabla/operacion" }
  - { id: FR-0243-02, desc: "replica embebida: pull/apply incremental de frames con read-your-writes y reconexion idempotente" }
  - { id: FR-0243-03, desc: "formato de frame versionado y checksums; consumidor lento no bloquea al writer" }
nf:
  - { id: NF-0243-01, desc: "lag de replica <= 1 commit tras pull; aplicar un frame es idempotente por LSN" }
  - { id: NF-0243-02, desc: "sin cambios al formato de frames CRC32C existente; CDC es una vista derivada" }
acceptance_criteria:
  - id: AC-0243-01
    given: una base con commits de INSERT/UPDATE/DELETE
    when: un consumidor CDC lee desde su ultimo LSN
    then: recibe exactamente las operaciones en orden y puede reanudar por LSN
    test: test_ac_0243_01_cdc_stream_ordered_resume
  - id: AC-0243-02
    given: una replica vacia y un origen con commits
    when: se aplican los frames
    then: la replica converge al mismo estado y reaplicar es idempotente
    test: test_ac_0243_02_replica_apply_idempotent
  - id: AC-0243-03
    given: un consumidor lento con checkpoint atrasado
    when: el writer sigue confirmando
    then: el writer no se bloquea y el checkpoint retiene lo minimo configurado
    test: test_ac_0243_03_slow_consumer_does_not_block_writer
exit_criteria:
  - cargo test -p ruscadb --test cdc_replica
  - crash/reconnect test con reanudacion por LSN
  - cargo xtask trace / contract / audit
---

# SPEC-0243 — CDC y réplica embebida basada en WAL

## Contexto

`SPEC-0138` (sync_replication) solo expone un `SyncProtocol::checkpoint` con
LSN y epoch; no hay stream de cambios ni réplica embebida. El audit M14 pide
CDC + réplica estilo libSQL/turso-sync con frames WAL.

## Propuesta

- API `cdc_stream(from_lsn, filter)` que decodifica frames de commit en
  operaciones lógicas por tabla (o cambios de páginas con esquema), con
  checkpoint de consumidor persistido.
- Replica embebida: cliente pull por lotes, apply transaccional idempotente
  (por LSN), y opción read-your-writes sobre el LSN local.
- Sin red en el core: el transporte (HTTP/archivo/cola) es un adapter
  inyectado (coherente con arquitectura hexagonal).

## Complejidad

- Stream: O(frames leídos) por lote; memoria O(lote).
- Apply: O(operaciones) por frame con dedupe por LSN.

## Riesgos

- Cambios de esquema: frames con DDL deben aplicarse en orden o rechazarse
  con error tipado.
- Retención del WAL: consumidor lento no indefinido; checkpoint por
  consumidor con limite y backpressure.
