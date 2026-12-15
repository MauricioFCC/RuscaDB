---
id: SPEC-0229
feature: encrypted_wal_checkpoint
status: proposed
maturity: placeholder
owner: storage-team
appetite_days: 10
boundaries:
  crates: [ruscadb-wal, ruscadb-txn, ruscadb]
  files:
    - crates/ruscadb-wal/src/lib.rs
    - crates/ruscadb-wal/src/compact.rs
    - crates/ruscadb/src/database/wal_checkpoint.rs
    - crates/ruscadb/src/database.rs
  out_of_scope: [rotacion de claves durante checkpoint, KMS externo, replicacion]
fr:
  - { id: FR-0229-01, desc: "checkpoint cifrado escribe un snapshot AEAD del heap, catalogo e indices con manifiesto atomico (checkpoint_lsn, epoch) via tmp+fsync+rename" }
  - { id: FR-0229-02, desc: "tras checkpoint durable, los segmentos WAL con lsn < checkpoint_lsn se truncan o rotan (reutiliza SegmentedWal)" }
  - { id: FR-0229-03, desc: "recovery tras crash a mitad de checkpoint: replay idempotente desde el ultimo checkpoint_lsn valido y descarte de snapshot parcial por checksum" }
  - { id: FR-0229-04, desc: "checkpoint incremental por lotes de N paginas con presupuesto de memoria y cota de latencia para writers" }
nf:
  - { id: NF-0229-01, desc: "cero perdida de commits confirmados (SI-1); WAL acotado por wal_max_segments" }
  - { id: NF-0229-02, desc: "p99 de commit durante checkpoint <= +20% sobre baseline; memoria acotada por presupuesto" }
  - { id: NF-0229-03, desc: "sin dependencias nuevas; mismo formato de frame CRC32C y sin ABI nuevo" }
acceptance_criteria:
  - id: AC-0229-01
    given: una base cifrada con WAL de 10k commits
    when: se ejecuta checkpoint y se reabre
    then: el numero de segmentos WAL baja y el reopen recupera exactamente las filas vivas
    test: test_ac_0229_01_encrypted_checkpoint_truncates
  - id: AC-0229-02
    given: un crash inyectado entre el snapshot y el rename del manifiesto
    when: se reabre la base
    then: el estado equivale al ultimo commit confirmado, sin duplicados ni perdidas
    test: test_ac_0229_02_crash_mid_checkpoint_recovers
  - id: AC-0229-03
    given: un snapshot cifrado con un bit-flip
    when: se intenta cargar
    then: devuelve error tipado accionable (sin panic) y cae a replay del WAL
    test: test_ac_0229_03_corrupt_snapshot_rejected
  - id: AC-0229-04
    given: writers concurrentes con c=64 durante un checkpoint incremental
    when: se mide la latencia de commit
    then: p99 <= baseline x 1.2 (slo_gate reproducible)
    test: test_ac_0229_04_checkpoint_latency_budget
exit_criteria:
  - cargo test -p ruscadb-wal -p ruscadb
  - cargo test -p ruscadb --all-features --test encrypted_rollback
  - cargo xtask trace / contract / audit
---

# SPEC-0229 — Checkpoint/compactación del WAL en modo cifrado

## Contexto

`specs/encrypted_pool.md` (SPEC-0106) deja fuera de alcance el
checkpoint/truncado del WAL en cifrado y `specs/wal_checkpoint_compact.md`
(SPEC-0228) devuelve `Unsupported` en ese modo. `docs/MVP.md` documenta que en
cifrado el WAL crece sin límite hasta un checkpoint futuro: cada commit añade
un overlay `page_id -> (lsn, offset)` y el `.data` no crece, de modo que un
proceso de escritura continuo termina sin espacio en disco.

## Propuesta

Reutilizar el protocolo de checkpoint de SPEC-0228 extendiéndolo con un
snapshot cifrado del estado consolidado:

1. Exigir modo escritura y ausencia de transacción activa.
2. Escribir un snapshot cifrado (AEAD con nonce único por segmento) de heap,
   catálogo e índices derivados en un fichero temporal; `fsync` y `rename`
   atómico; validar con checksum de segmento.
3. Persistir el manifiesto (`checkpoint_lsn`, `epoch`) de forma atómica.
4. Rotar/truncar los segmentos WAL cuyo `lsn < checkpoint_lsn` con
   `SegmentedWal` (SPEC-0168); conservar el `wal_max_segments` configurado.
5. Tras el truncado, reconstruir el overlay desde el snapshot + cola WAL.

## Seguridad ante crash

- Snapshot parcial o corrupto: se descarta por checksum y se recupera por
  replay completo del WAL (el manifiesto anteror sigue siendo válido).
- Crash tras publicar el snapshot pero antes del manifiesto: recovery usa el
  último `checkpoint_lsn` válido; replay idempotente.
- Crash durante el truncado: el orden snapshot durable → manifiesto → truncado
  de segmentos garantiza que nunca se pierde un commit confirmado.

## Complejidad

- Checkpoint completo: O(P) E/S de páginas + O(W) sellado AEAD, memoria O(N)
  por lote configurable.
- Recovery: O(cola WAL desde `checkpoint_lsn`), no O(WAL histórico).

## Riesgos

- Nonce reuse si se reutiliza un LSN tras truncar: el generador de nonces debe
  derivar de (epoch, segmento, LSN) y quedar cubierto por test de regresión.
- Interacción con lectores concurrentes: el checkpoint debe respetar el
  horizonte MVCC (mínimo snapshot activo).

## Fuera de alcance

Rotación de claves durante el checkpoint y KMS externo (ver SPEC-0143 y
SPEC-0251); replicación multi-nodo.
