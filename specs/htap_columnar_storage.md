---
id: SPEC-0241
feature: htap_columnar_storage
status: proposed
maturity: placeholder
owner: storage-team
appetite_days: 28
boundaries:
  crates: [ruscadb, ruscadb-storage, ruscadb-query]
  files:
    - crates/ruscadb/src/columnar.rs
    - crates/ruscadb/src/compression.rs
    - crates/ruscadb/tests/htap_storage.rs
  out_of_scope: [Parquet/Iceberg externos, GPU, compresion de red]
fr:
  - { id: FR-0241-01, desc: "compactacion fila->columnar (RCOL1) con segmentos inmutables y zone maps min/max por columna" }
  - { id: FR-0241-02, desc: "bloom filters por segmento y late materialization para predicados selectivos" }
  - { id: FR-0241-03, desc: "FSST para strings y zstd/LZ4 opcionales en pagina fisica con formato versionado" }
  - { id: FR-0241-04, desc: "predicate pushdown al scan columnar via zone maps/bloom y metricas de skipping" }
nf:
  - { id: NF-0241-01, desc: "lectura analitica >= 3x fila a fila en scan/filtro/agg sobre 1M filas; memoria O(segmento)" }
  - { id: NF-0241-02, desc: "escritura OLTP sin regresion > 10%; formato antiguo legible (compatibilidad)" }
acceptance_criteria:
  - id: AC-0241-01
    given: una tabla con 1M filas y un predicado de rango
    when: se consulta con zone maps
    then: se saltan segmentos y el resultado coincide con scan completo
    test: test_ac_0241_01_zone_map_pruning
  - id: AC-0241-02
    given: columnas de texto repetidas
    when: se comprime con FSST
    then: el ratio cumple el umbral y la decodificacion es exacta
    test: test_ac_0241_02_fsst_exact_roundtrip
  - id: AC-0241-03
    given: segmentos con bloom filter
    when: se busca igualdad por valor
    then: se descartan segmentos sin match y no hay falsos negativos
    test: test_ac_0241_03_bloom_filter_no_false_negatives
  - id: AC-0241-04
    given: una base existente con formato previo
    when: se abre y consulta con el binario nuevo
    then: los datos se leen identicos sin migracion destructiva
    test: test_ac_0241_04_backward_format_compat
exit_criteria:
  - cargo test -p ruscadb --test htap_storage
  - bench scan/filtro/agg vs fila a fila
  - cargo xtask trace / contract / audit
---

# SPEC-0241 — Almacenamiento HTAP columnar con compresión

## Contexto

`SPEC-0110` (columnar_engine) es un `ColumnarTable` básico en memoria y
`SPEC-0154`/`SPEC-0226` cubren zstd de WAL y top-k; no existe compactación
fila→columnar persistente, zone maps, bloom filters, FSST ni late
materialization. El audit M12 lo propone como brecha HTAP frente a DuckDB.

## Propuesta

- Formato columnar versionado `RCOL1` por segmentos inmutables con footer de
  metadatos (min/max/null count, offsets, checksum).
- Bloom filter por columna de alta cardinalidad; poda en scan con predicados
  de igualdad y rango.
- FSST para strings (diccionario por bloque) y zstd/LZ4 opcionales por
  página, compatibles con lectura del formato row actual.
- Compactación asíncrona/incremental respetando snapshots MVCC; late
  materialization para columnas no usadas.

## Complejidad

- Scan con poda: O(segmentos visitados × filas del segmento) con skip O(1)
  por zone map; memoria O(segmento) por batch.
- Escritura: append al heap/WAL actual; compactación O(n) amortizada.

## Riesgos

- Incompatibilidad de formato: header/footer versionados y test de lectura
  hacia atrás.
- Corrupción de diccionario FSST: checksum por bloque y fallback a raw.
