---
id: SPEC-0238
feature: async_io_native
status: proposed
maturity: placeholder
owner: storage-team
appetite_days: 22
boundaries:
  crates: [ruscadb-storage, ruscadb-wal, ruscadb]
  files:
    - crates/ruscadb-storage/src/
    - crates/ruscadb-wal/src/
    - crates/ruscadb/src/async_io.rs
    - crates/ruscadb/tests/async_io_native.rs
  out_of_scope: [rewrite total async, red de red, GPU]
fr:
  - { id: FR-0238-01, desc: "puerto AsyncIo con backend io_uring (Linux) e IOCP (Windows) detras de feature, con fallback sincrono" }
  - { id: FR-0238-02, desc: "lectura/escritura de paginas y fsync de group commit sobre completions sin bloquear el executor" }
  - { id: FR-0238-03, desc: "configuracion de cola/worker y timeouts; errores tipados y cancelacion segura" }
nf:
  - { id: NF-0238-01, desc: "sin dependencias en build por defecto; feature opt-in por SO" }
  - { id: NF-0238-02, desc: "latencia p50/p99 de lectura >= rendimiento sincrono; 0 data races (loom/Miri)" }
acceptance_criteria:
  - id: AC-0238-01
    given: feature async-io-native en Linux
    when: se leen y escriben paginas via io_uring
    then: bytes y checksums coinciden con el camino sincrono
    test: test_ac_0238_01_uring_roundtrip
  - id: AC-0238-02
    given: feature async-io-native en Windows
    when: se ejecutan lecturas/escrituras via IOCP
    then: comportamiento identico a Linux y sin handles filtrados
    test: test_ac_0238_02_iocp_roundtrip
  - id: AC-0238-03
    given: group commit con N writers y backend async
    when: se confirma un grupo
    then: un solo fsync cubre el grupo y los commits ack'd sobreviven a crash
    test: test_ac_0238_03_group_commit_async_durable
exit_criteria:
  - cargo test -p ruscadb --all-features --test async_io_native
  - CI linux + windows
  - bench p50/p99 sync vs async
---

# SPEC-0238 — I/O asíncrono nativo (io_uring / IOCP)

## Contexto

`SPEC-0151` (async_io) expone un `AsyncReader` en memoria/sin runtime; no usa
`io_uring` ni IOCP. El audit M9 lo identifica como brecha de rendimiento y
concurrencia. En Windows (entorno objetivo del proyecto) el backend natural es
IOCP; en Linux, io_uring.

## Propuesta

- Trait `AsyncIo` en `ruscadb-storage` con operaciones `read_page`,
  `write_page`, `fsync`, `sync_data` devolviendo futures/estado.
- Backend `io_uring` (feature `async-io-uring`) y `IOCP` (feature
  `async-io-iocp`); fallback al camino sincrono cuando no aplique.
- Integración con el group commit del WAL: las peticiones de fsync se
  completan por IOCP/io_uring y despiertan a los waiters del grupo.
- Cola acotada y cancelación segura al drop sin dejar operaciones huérfanas.

## Complejidad

- Por página O(1) operaciones asíncronas; memoria O(cola × tamaño página).
- Sin cambio en formato de página ni WAL.

## Riesgos

- `unsafe` inevitable en FFI/syscalls: confinarlo en módulo y ampliar
  `unsafe-allowlist.toml` con presupuesto y `// SAFETY:`; probar en looms y
  sanitizers.
- Diferencias semánticas de `fsync` entre Windows y Linux: tests de crash
  harness compartidos.
