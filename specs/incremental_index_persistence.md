---
id: SPEC-0235
feature: incremental_index_persistence
status: proposed
maturity: placeholder
owner: index-team
appetite_days: 20
boundaries:
  crates: [ruscadb, ruscadb-vector, ruscadb-graph, ruscadb-fts, ruscadb-storage]
  files:
    - crates/ruscadb/src/indexes.rs
    - crates/ruscadb/src/database.rs
    - crates/ruscadb/tests/index_persistence.rs
  out_of_scope: [distributed, mmap unsafe fuera de presupuesto, indices de terceros]
fr:
  - { id: FR-0235-01, desc: "persistencia incremental de indices derivados (HNSW, CSR, invertido/FTS) con WAL de indice y carga lazy/mmap" }
  - { id: FR-0235-02, desc: "updates incrementales en vez de rebuild-from-rows en reap/reopen: tombstones + consolidacion por segmento" }
  - { id: FR-0235-03, desc: "recuperacion crash-safe por segmento con checksum; segmento parcial se descarta y se reconstruye solo del prefijo afectado" }
  - { id: FR-0235-04, desc: "metricas de segmentos, bytes en disco y tiempo de reopen/reap" }
nf:
  - { id: NF-0235-01, desc: "reopen de indice O(segmentos), no O(filas vivas) cuando no hay cambios; memoria acotada" }
  - { id: NF-0235-02, desc: "resultados KNN/MATCH/TRAVERSE identicos a reconstruir desde filas" }
acceptance_criteria:
  - id: AC-0235-01
    given: una tabla con vectores, texto y aristas persistida
    when: se reabre la base
    then: el time de carga es O(segmentos) y los resultados coinciden con el rebuild
    test: test_ac_0235_01_reopen_loads_persisted_indexes
  - id: AC-0235-02
    given: un borrado seguido de reap
    when: se consulta por indice
    then: las filas purgadas no aparecen y no se reconstruye todo el indice
    test: test_ac_0235_02_reap_incremental_no_rebuild
  - id: AC-0235-03
    given: un segmento de indice con checksum invalido
    when: se carga
    then: error accionable y reconstruccion desde filas sin panic
    test: test_ac_0235_03_corrupt_segment_rebuild
exit_criteria:
  - cargo test -p ruscadb --test index_persistence
  - bench reopen/reap con >100k filas
  - cargo xtask check-size / trace / contract
---

# SPEC-0235 — Persistencia incremental de índices derivados

## Contexto

`SPEC-0101` (derived_index_compaction) reconstruye HNSW, CSR y FTS desde las
filas vivas en `reap()` y `SPEC-0173` serializa HNSW como snapshot completo
(`RHNSW1`). Eso implica O(n) en cada reopen/reap y un techo de RAM al
materializar el índice completo; el audit lo señala como brecha estructural
(M6).

## Propuesta

- Formato de índice por segmentos inmutables + segmento mutable pequeño, con
  WAL de índice (o entradas en WAL existente) para inserciones/borrados.
- Tombstones por segmento y consolidación incremental (merge policy por
  tamaño/ratio), sin reconstruir desde el heap.
- Carga lazy/mmap opcional (feature `index-mmap`, unsafe acotado o crate
  seguro) con verificación de checksum por segmento.
- `rebuild_indexes` queda como fallback de reparación ante corrupción.

## Complejidad

- Inserción: O(log n) en el segmento mutable.
- Reopen: O(segmentos + bitmap) si no hay pendientes; O(Δ) al aplicar cola WAL.
- Reap: O(filas purgadas + segmentos afectados), no O(n) total.

## Invariantes

- Consulta idéntica al rebuild-from-rows (oráculo congelado).
- Un segmento corrupto nunca causa panic: se descarta y se reconstruye.
- El índice persistido nunca es fuente de verdad: el heap + WAL lo son.

## Riesgos

- Compatibilidad de formato: header versionado y migración explícita.
- Concurrencia con checkpoint (SPEC-0228/0229) y branch/merge (SPEC-0252).
