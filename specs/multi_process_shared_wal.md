---
id: SPEC-0232
feature: multi_process_shared_wal
status: proposed
maturity: placeholder
owner: storage-team
appetite_days: 18
boundaries:
  crates: [ruscadb-wal, ruscadb-txn, ruscadb]
  files:
    - crates/ruscadb-wal/src/lib.rs
    - crates/ruscadb-wal/src/compact.rs
    - crates/ruscadb/src/lock.rs
    - crates/ruscadb/tests/multiprocess_wal.rs
  out_of_scope: [multi-writer cross-proceso, clustering, replicacion remota, red]
fr:
  - { id: FR-0232-01, desc: "sidecar de indice WAL en memoria compartida (.rshm) con 1 writer y N lectores cross-proceso" }
  - { id: FR-0232-02, desc: "los lectores abren sin lock exclusivo y toman snapshots consistentes via last_committed_tx/checkpoint_lsn publicados atomicamente" }
  - { id: FR-0232-03, desc: "un lector activo fija el horizonte que impide avanzar/truncar el checkpoint (backpressure)" }
  - { id: FR-0232-04, desc: "locks portables (flock/ LockFileEx) y recovery del sidecar ante proceso muerto" }
nf:
  - { id: NF-0232-01, desc: "latencia de lectura cross-proceso <= 2x lectura in-process; sin busy-wait" }
  - { id: NF-0232-02, desc: "sin dependencias no portables; Windows y Linux en CI" }
acceptance_criteria:
  - id: AC-0232-01
    given: un writer y dos lectores en procesos separados
    when: el writer confirma commits
    then: cada lector mantiene su snapshot y ve los commits al refrescar
    test: test_ac_0232_01_multiprocess_readers_snapshot
  - id: AC-0232-02
    given: un lector con snapshot abierto
    when: el writer intenta checkpoint
    then: el checkpoint no trunca lo necesario por el lector y devuelve estado tipado
    test: test_ac_0232_02_reader_blocks_checkpoint
  - id: AC-0232-03
    given: un escritor muerto con el sidecar .rshm presente
    when: otro proceso abre la base
    then: el recovery reconstruye el indice WAL y los commits ack'd sobreviven
    test: test_ac_0232_03_crash_sidecar_recovery
exit_criteria:
  - cargo test -p ruscadb --test multiprocess_wal
  - CI ubuntu + windows
  - cargo xtask trace / contract / audit
---

# SPEC-0232 — WAL compartido entre procesos (1 writer + N lectores)

## Contexto

El lock `<data>.lock` (SPEC-0076) impide abrir una segunda instancia de
escritura y los lectores `open_readonly` (SPEC-0109) tienen visibilidad
limitada al ultimo estado conocido al abrir. SQLite WAL y Turso usan un
sidecar de memoria compartida (WAL-index) para que N lectores vean commits
nuevos sin bloquear al writer.

## Propuesta

- Fichero sidecar `.rshm` mapeado en memoria con cabecera versionada
  (magic, version, `last_committed_tx`, `checkpoint_lsn`, tabla de frames).
- Writer único: publica cada commit con store-release tras fsync del WAL;
  lectores hacen load-acquire y fijan su snapshot.
- Protocolo de lectura: un lector puebla su snapshot y registra un pin;
  el checkpoint respeta el mínimo pin activo (análogo a `wal-index`).
- Portabilidad: locks de fichero con `std::fs` + regiones críticas cortas;
  sin `unsafe` fuera de allowlist si se requiere mmap (evaluar feature).

## Complejidad

- Commit: O(1) por publicación de metadatos + fsync del WAL.
- Lectura: O(1) para refrescar snapshot; lectura de páginas igual que hoy.
- Memoria compartida: O(frames activos), acotada por configuración.

## Invariantes

- Un lector nunca observa un commit cuyo WAL no esté durable.
- Un proceso muerto no bloquea indefinidamente: recovery por PID/lock.
- Sin cambios al formato de frames CRC32C.

## Riesgos

- `mmap` compartido seguro en Rust (unsafe acotado + presupuesto) o
  alternativa con lectura de índice desde fichero.

## Fuera de alcance

Multi-writer cross-proceso (solo se permite un writer a la vez); replicación
remota queda en SPEC-0243.
