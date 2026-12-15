---
id: SPEC-0228
feature: wal_checkpoint_compact
status: implemented
maturity: real
owner: storage-team
appetite_days: 5
boundaries:
  crates: [ruscadb, ruscadb-wal, ruscadb-core]
  files:
    - crates/ruscadb-core/src/error.rs
    - crates/ruscadb-wal/src/lib.rs
    - crates/ruscadb-wal/src/compact.rs
    - crates/ruscadb/src/database.rs
    - crates/ruscadb/src/database/wal_checkpoint.rs
    - crates/ruscadb/src/lib.rs
    - crates/ruscadb/tests/wal.rs
    - specs/wal_checkpoint_compact.md
  out_of_scope:
    - checkpoint en modo cifrado (el overlay cifrado necesita diseno propio)
    - replicacion, sync multi-nodo o segmentacion de multiples archivos
    - cambiar el formato de frames CRC32C ni romper recovery
fr:
  - { id: FR-0228-01, desc: "Database expone una operacion publica de checkpoint/compactacion del WAL que vuelca las paginas confirmadas al .data y trunca/rota el WAL tras un commit consistente" }
  - { id: FR-0228-02, desc: "la operacion es idempotente y segura ante crash: si se interrumpe, el recovery actual reconstruye el estado sin perder commits" }
  - { id: FR-0228-03, desc: "el manifiesto refleja el checkpoint_lsn tras compactar y un reopen tiene exito con el .data + .wal + .manifest resultantes" }
nf:
  - { id: NF-0228-01, desc: "sin dependencias nuevas; memoria acotada; no cambia el formato persistido ni el ABI" }
  - { id: NF-0228-02, desc: "la compactacion no se ejecuta con transacciones activas; error tipado RuscaError si hay tx viva" }
acceptance_criteria:
  - id: AC-0228-01
    given: una base con N commits y WAL acumulado
    when: se ejecuta el checkpoint publico y se reabre la base
    then: "el estado logico es identico y el tamano del WAL baja al ultimo marcador compactado"
    test: test_ac_0228_01_checkpoint_compacts_wal_and_reopens
  - id: AC-0228-02
    given: una caida simulada a mitad del checkpoint (fichero truncado o copia previa)
    when: se reabre con recovery
    then: "no se pierde ningun commit previo y el WAL corrupto se trunca en el ultimo frame valido"
    test: test_ac_0228_02_crash_mid_checkpoint_recovery
  - id: AC-0228-03
    given: una transaccion activa
    when: se solicita checkpoint
    then: "devuelve error tipado y no modifica .data/.wal/.manifest"
    test: test_ac_0228_03_active_tx_rejected_without_mutation
  - id: AC-0228-04
    given: una base cifrada o abierta en solo lectura
    when: se solicita checkpoint
    then: "devuelve Unsupported (cifrado) o ReadOnly (sin escritura) sin modificar archivos"
    test: test_ac_0228_04_encrypted_and_readonly_rejected
exit_criteria:
  - cargo test -p ruscadb --all-features --test wal
  - cargo test -p ruscadb-wal
  - cargo xtask check-architecture
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0228 — Checkpoint/compactacion publica del WAL

> Renumerada de SPEC-0224 a SPEC-0228 en `feat/heavy-gaps`: SPEC-0224 ya está
> ocupada por `pgwire_auth_tls.md`. El archivo conserva el nombre pedido
> (`wal_checkpoint_compact.md`).

## Contexto

Un consumidor embebido (Misellium-Edge-AI) mantiene una base shadow con
escrituras frecuentes y reaperturas por proceso. Evidencia local 2026-12-15:
`shadow.wal` = **1.637 GB** frente a `shadow.ruscadb` = **2.80 MB** y
`shadow.jsonl` = **158 KB**. En modo claro el WAL no expone una operacion
publica de checkpoint/truncado en `Database`; el unico `checkpoint` publico
esta en `ruscadb_wal`/`SegmentedWal` o en el protocolo de sync, no en la
fachada embebida. El consumidor no puede acotar el crecimiento sin borrar
archivos a mano (riesgo de corrupcion).

## Propuesta

- `Database::checkpoint(&mut self) -> Result<CheckpointReport, RuscaError>`:
  exige modo escritura, modo claro y `active_tx().is_none()`, sincroniza
  `.data`, persiste el manifiesto con su `checkpoint_lsn` y reduce el `.wal`
  a un unico marcador `Checkpoint` (con LSN monotono) de forma segura ante
  crash; devuelve bytes antes/despues, LSN y `epoch`.
- Reutiliza `ruscadb-wal` (`Wal`) y el recovery existente; no duplica logica
  de frames ni cambia CRC32C.
- En modo cifrado devuelve `RuscaError::Unsupported` documentado (fuera de
  alcance). En solo lectura devuelve `RuscaError::ReadOnly`. Con transaccion
  activa devuelve `RuscaError::ActiveTransaction` sin tocar archivos.

## Seguridad ante crash

Orden: (1) `.data` durable; (2) manifiesto atomico; (3) WAL: se invalida la
cabecera del primer frame y se sincroniza, se trunca a cero y se escribe el
marcador `Checkpoint` con `payload = checkpoint_lsn` (LSN siguiente). Un crash
deja el WAL antiguo completo (replay idempotente) o sin frames validos (el
estado vive en `.data` + manifiesto), nunca un prefijo de commits antiguos.
Si el marcador se pierde, `adopt_recovered_lsn` conserva el `checkpoint_lsn`
del manifiesto y eleva `next_lsn` para mantener la monotonia.

## Nota para consumidores

Mientras esta spec no se implemente, Misellium 0274 reduce la amplificacion
local (solo envia el delta de outcomes al espejo) y no borra `shadow.wal` a
mano. La compactacion del archivo existente es una operacion de mantenimiento
separada que debe hacerse con la base cerrada.
