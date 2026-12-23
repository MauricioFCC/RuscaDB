---
id: SPEC-0254
feature: columnar_projection
status: implemented
maturity: real
owner: storage-team
appetite_days: 5
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/arrow_columnar.rs
    - crates/ruscadb/tests/arrow_columnar.rs
  out_of_scope:
    - SQL OLAP completo
    - export Parquet
    - distribucion
fr:
  - { id: FR-0254-01, desc: "ArrowColumnarTable expone proyeccion por columnas y filtro por predicado booleano deterministas" }
nf:
  - { id: NF-0254-01, desc: "O(filas x columnas proyectadas); sin copiar columnas no seleccionadas ni filas descartadas" }
acceptance_criteria:
  - id: AC-0254-01
    given: una tabla Arrow con columnas id, nombre y valor
    when: se proyecta un subconjunto de columnas en el orden pedido
    then: "el resultado conserva filas, tipos y el orden solicitado"
    test: test_ac_0254_01_project_preserves_order_types
  - id: AC-0254-02
    given: una tabla con filas que mezclan predicados
    when: se aplica un filtro booleano por columna
    then: "solo quedan las filas que cumplen y el orden relativo se conserva"
    test: test_ac_0254_02_filter_preserves_rows_order
  - id: AC-0254-03
    given: una columna o indice inexistente en proyeccion/filtro
    when: se invoca la operacion
    then: "devuelve RuscaError tipado sin panico y sin mutar la tabla original"
    test: test_ac_0254_03_missing_column_typed_error
exit_criteria:
  - cargo test -p ruscadb --features arrow-columnar --test arrow_columnar
  - cargo xtask check-architecture
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0254 — Proyeccion y filtro sobre ArrowColumnarTable

## Outcome medible

`ArrowColumnarTable` gana `project(&[&str])` y `filter(&str, ...)` (o predicado
tipado) que devuelven una tabla nueva con el esquema resultante y sin perder
tipos, habilitando el consumo vectorizado desde Misellium/CQE sin reescribir
filas en strings.

## Contexto (peticion de Misellium-Edge-AI)

Misellium-Edge-AI (`docs/specs/rusca-columnar-engine.md`, 0032) propone
migrar `columnar_summary`/`columnar_outcomes` de `ColumnarTable` basico a
`ArrowColumnarTable` y exponer proyeccion/exportacion para CQE/Polars. RuscaDB
ya tiene `ArrowColumnarTable` (`crates/ruscadb/src/arrow_columnar.rs`) con
append/scan y `insert_arrow_batch`, pero carece de proyeccion y filtro sobre
la tabla ya construida.

## Propuesta

- Implementar `project` y `filter` sobre la representacion en RecordBatch, respetando el schema y los tipos Arrow (Int64/Float64/Utf8/Boolean).
- El filtro acepta una mascara booleana o una condicion tipada pequeña (columna, operador, valor) sin evaluar RQL completo.
- Las operaciones son no destructivas: devuelven nueva tabla; `&self` no muta.
- Reutilizar `ArrowColumnarType` y el patron de conversion de batches existente; documentar errores tipados para columna inexistente o tipo incompatible.

## Riesgos y mitigacion

- El coste de filtrar debe ser una pasada por fila; medir con N/2N/4N si se anaden predicados compuestos.
- No confundir proyeccion de columnas con seleccion de filas: la API debe nombrar ambas operaciones de forma distinta.

## Rollback

Revertir los metodos nuevos; no hay cambios de formato ni de feature flags.
