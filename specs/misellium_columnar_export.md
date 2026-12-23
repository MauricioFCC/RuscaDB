---
id: SPEC-0253
feature: columnar_export
status: implemented
maturity: real
owner: storage-team
appetite_days: 5
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/arrow_columnar.rs
    - crates/ruscadb/Cargo.toml
  out_of_scope:
    - Lance
    - S3
    - formatos distintos de Arrow IPC
    - export desde CLI de Misellium
fr:
  - { id: FR-0253-01, desc: "Database exporta una tabla o un RecordBatch a Arrow IPC stream/file determinista con feature arrow-columnar" }
nf:
  - { id: NF-0253-01, desc: "sin dependencias nuevas; memoria acotada por lote; el store interno no cambia" }
acceptance_criteria:
  - id: AC-0253-01
    given: una tabla relacional con columnas Int64/Float64/Utf8/Boolean
    when: se exporta a Arrow IPC y se reimporta con insert_arrow_ipc
    then: "el numero de filas y los valores coinciden"
    test: test_ac_0253_01_export_import_roundtrip
  - id: AC-0253-02
    given: un lote Arrow previamente insertado con insert_arrow_batch
    when: se exporta de nuevo a IPC
    then: "el schema conserva nombres y tipos y el round-trip es equivalente"
    test: test_ac_0253_02_export_batch_schema
  - id: AC-0253-03
    given: la feature arrow-columnar esta desactivada
    when: se compila el crate
    then: "no hay simbolos de exportacion ni dependencia arrow activa"
    test: test_ac_0253_03_export_gated_without_arrow
exit_criteria:
  - cargo test -p ruscadb --features arrow-columnar --test arrow_columnar
  - cargo test -p ruscadb --features arrow-columnar --test arrow_columnar_gate
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0253 — Exportacion Arrow IPC desde Database

## Outcome medible

`Database` ya importa `RecordBatch`/IPC con `insert_arrow_batch` e
`insert_arrow_ipc`, pero no existe el camino inverso de exportacion. Misellium
necesita exportar datos ya almacenados a Arrow IPC para consumo de CQE/Polars
sin que RuscaDB conozca el CLI del consumidor.

## Contexto (peticion de Misellium-Edge-AI)

Misellium-Edge-AI (`docs/specs/rusca-columnar-export.md`, 0033) quiere
reutilizar el exportador Arrow/Lance. Los adaptadores externos `RuscaArrowTable`
y `RuscaLanceTable` se eliminaron en Misellium (decision delete, 2026-11-05),
pero RuscaDB cuenta con Arrow IPC de entrada y `ArrowColumnarTable`; falta el
camino de salida desde el store.

## Propuesta

- Anadir `Database::export_arrow_ipc(&self, table: &str, filter: Option<...>) -> Result<Vec<u8>, RuscaError>` o una API equivalente que lea filas por lotes y construya `RecordBatch`.
- Reutilizar `arrow::ipc::writer::StreamWriter`/`FileWriter` detras de `#[cfg(feature = "arrow-columnar")]`; cero impacto en builds sin la feature.
- Mantener NULL y tipos relacionales mapeados desde `ScalarValue`; orden estable por RecordId.
- Documentar que Parquet/Lance/S3 quedan fuera de esta spec (adaptadores externos).

## Riesgos y mitigacion

- Serializar un batch en memoria puede duplicar el pico; procesar por chunks (por ejemplo 1024 filas) y declarar el limite.
- No prometer parquet/lance sin dependencia; el outcome es Arrow IPC portable.

## Rollback

Revertir el metodo de exportacion y sus tests; no migra datos ni cambia el store.
