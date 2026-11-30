---
id: SPEC-0212
feature: bulk_write_path
status: implemented
maturity: real
owner: storage-team
appetite_days: 8
boundaries:
  crates: [ruscadb-ffi, ruscadb, ruscadb-query, ruscadb-storage, ruscadb-wal, ruscadb-vector]
  files:
    - crates/ruscadb-ffi/src/lib.rs
    - crates/ruscadb/src/database.rs
    - crates/ruscadb/src/indexes.rs
    - crates/ruscadb-query/src/lexer.rs
    - crates/ruscadb-storage/src/**
    - crates/ruscadb-wal/src/**
    - crates/ruscadb-vector/src/**
  out_of_scope:
    - cambio de formato de pagina (compatibilidad binaria)
    - reescritura del planner
    - compresion de WAL (SPEC existente)
fr:
  - { id: FR-0212-01, desc: "ruscadb_begin / ruscadb_commit explicitos para agrupar N inserts en una transaccion" }
  - { id: FR-0212-02, desc: "ruscadb_insert_batch(handle, table, records_json, out_ids) con una sola entrada por lote" }
  - { id: FR-0212-03, desc: "mantenimiento de indices diferido a commit: un solo bulk-build por lote, no por fila" }
  - { id: FR-0212-04, desc: "group commit del WAL: un fsync por transaccion, no por sentencia" }
  - { id: FR-0212-05, desc: "parser de vectores acepta notacion cientifica (1e-05) y rechaza con error tipado lo demas" }
nf:
  - { id: NF-0212-01, desc: "t(2N)/t(N) <= 2.5 en insercion por lotes (linealidad)" }
  - { id: NF-0212-02, desc: "10 000 filas de 64 dimensiones en <= 5 s en hardware de referencia" }
  - { id: NF-0212-03, desc: "durabilidad intacta: replay del WAL reconstruye el lote completo tras crash" }
  - { id: NF-0212-04, desc: "0 regresiones en lectura: mismas filas que insert unitario" }
acceptance_criteria:
  - id: AC-0212-01
    given: una tabla vacia y 2 000 filas
    when: se insertan con ruscadb_insert_batch
    then: todas las filas son legibles y el tiempo es <= 1/10 del insert por fila actual
    test: test_ac_0212_01_batch_roundtrip
  - id: AC-0212-02
    given: lotes de N y 2N filas
    when: se mide el tiempo de insercion
    then: t(2N)/t(N) <= 2.5 (sin comportamiento cuadratico)
    test: test_ac_0212_02_linear_scaling
  - id: AC-0212-03
    given: una transaccion con 500 inserts y un corte simulado tras el commit
    when: se reabre la base y se reproduce el WAL
    then: el lote completo esta presente (durabilidad)
    test: test_ac_0212_03_wal_replay_batch
  - id: AC-0212-04
    given: un indice vectorial existente
    when: se inserta un lote
    then: el indice se construye una sola vez por lote (contador de builds == 1)
    test: test_ac_0212_04_single_index_build
  - id: AC-0212-05
    given: un vector con valores 1e-05 y 1e+20
    when: se parsea en una query KNN
    then: se acepta y el resultado coincide con el valor float32
    test: test_ac_0212_05_vector_exponent_parser
  - id: AC-0212-06
    given: un lote con una fila invalida
    when: se ejecuta ruscadb_insert_batch
    then: la transaccion aborta completa (atomicidad) y devuelve RC_DOMAIN_ERROR
    test: test_ac_0212_06_batch_atomicity
exit_criteria:
  - cargo test -p ruscadb-ffi --test spec_0212 --all-features
  - cargo test -p ruscadb-storage --all-features
  - cargo clippy --workspace --all-targets --all-features -- -D warnings
  - cargo xtask trace
  - cargo xtask contract
  - cargo mutants -p ruscadb -- mutation score >= 70% en el path de escritura
rollback:
  - feature flag `batch-write` (off por defecto); retirar los simbolos y volver al insert unitario sin migracion
sandbox:
  - cargo test -p ruscadb-ffi --test spec_0212 batch
---

# SPEC-0212 — Camino de escritura por lotes (O(n²) → O(n))

## Contexto

Medición real desde SWARMIND (DLL actual, Windows, `RuscaDBStore.insert` con
metadata + gobernanza, vector 64-384 dims):

| N filas | RuscaDB (insert por fila) | LanceDB (persistente) |
|---|---|---|
| 200 | 8.2 s | — |
| 300 | 12.7 s | — |
| 1 000 | 216.3 s | 0.11 s |

La insercion de RuscaDB crece de forma **superlineal** (~n²): 200→300 filas
(+50 %) cuesta +55 % de tiempo por fila, y 1 000 filas tardan 17× más que la
extrapolación lineal de 200. El pool de páginas no es la causa (64 vs 2 048
marcos: 12.7 s vs 11.9 s con N=300).

El coste aparece por sentencia, no por fila de usuario: la API FFI expone
`ruscadb_insert_record` (una fila) y `ruscadb_commit`, sin `begin` explícito,
de modo que cada insert paga mantenimiento de índices y su propia entrada de
WAL/fsync. Con N filas, el índice vectorial y los B-tree secundarios se
actualizan N veces en lugar de una.

## Superficie

Aditivo en el C-ABI y en el camino de escritura. Fuera de alcance: cambio de
formato de página, planner y compresión de WAL.

```c
int ruscadb_begin(RuscadbHandle* h);
int ruscadb_insert_batch(RuscadbHandle* h, const char* table,
                         const char* records_json, char* out_ids, size_t buf_len);
int ruscadb_commit(RuscadbHandle* h);   // ya existe
```

## Notas de diseño

| Decisión | Alternativa descartada | Motivo |
|---|---|---|
| Índices se construyen al commit | mantener índice fila a fila | un bulk-build por lote es O(n log n) en vez de O(n²) |
| Group commit del WAL | fsync por sentencia | mismo patrón que PostgreSQL/SQLite (amortizar el coste de durabilidad) |
| `records_json` con la forma externa del ABI | formato binario nuevo | consistencia con `ruscadb_execute` y los drivers |
| Transacción explícita (`begin`) | autocommit implícito | atomicidad del lote y control del punto de fsync |
| Parser de vectores acepta `e`/`E` | exigir notación posicional | los embeddings float32 reales la usan; el cliente ya la evita, pero el motor no debe fallar |

Referencias: SQLite (transacciones + statement cache), PostgreSQL (group
commit, extended query), DuckDB (append por lotes), LSM/DiskANN (bulk build de
índices). La métrica de aceptación es la **linealidad medida**, no una
afirmación.

## Estado de implementación (2026-11-30)

- `ruscadb_begin` + `ruscadb_insert_batch` + `ruscadb_commit`: un solo `fsync`
  y una sola carga/persistencia de catálogo por lote; `insert_many` valida
  todas las filas antes de escribir (atomicidad) y hace un `finalize()` CSR.
- `Database::index_build_count` verifica AC-0212-04 (1 build por lote).
- El lexer acepta exponentes `1e-05`/`1E+20` en vectores KNN.
- Tests `spec_0212` (6 ACs) y wrapper Python con `prepare`/`execute_prepared`.
- Node/WASM quedan fuera de este corte (ver research trail).

## Riesgos

- Un crash antes del commit deja el lote fuera (correcto y documentado).
- El bulk-build puede duplicar memoria del índice: cota explícita y fallback a
  build incremental si el lote excede el presupuesto.
- La atomicidad exige staging de filas: se valida contra un presupuesto de
  memoria (NF-0212-03) antes de aceptar el lote.
