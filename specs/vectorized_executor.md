---
id: SPEC-0236
feature: vectorized_executor
status: proposed
maturity: placeholder
owner: query-team
appetite_days: 30
boundaries:
  crates: [ruscadb, ruscadb-query, ruscadb-core, xtask]
  files:
    - crates/ruscadb-exec/ (nuevo crate adapter)
    - crates/ruscadb/src/executor/
    - crates/ruscadb/tests/vectorized_parity.rs
  out_of_scope: [GPU (SPEC-0239), JIT, cambio de formato persistido]
fr:
  - { id: FR-0236-01, desc: "nuevo crate ruscadb-exec (adapter, depende solo de core) con operadores pull por lotes columnar de 1024-4096 filas" }
  - { id: FR-0236-02, desc: "operadores Scan/Filter/Project/HashAgg/HashJoin/Sort/Limit/KNN/FTS/Traverse y planner que emite el arbol nuevo" }
  - { id: FR-0236-03, desc: "SIMD real para L2/cosine/dot/BM25/ALP via pulp/wide/multiversion o crate ruscadb-simd con unsafe presupuestado; fallback escalar" }
  - { id: FR-0236-04, desc: "paralelismo morsel-driven con work-stealing y presupuesto de hilos; resultados deterministas" }
  - { id: FR-0236-05, desc: "diferencial legacy vs vectorized en CI con feature vectorized off por defecto hasta paridad" }
nf:
  - { id: NF-0236-01, desc: "scan >= 5x vs legacy en 1M filas; KNN exacto >= 4x con SIMD" }
  - { id: NF-0236-02, desc: "paridad de resultados 100% en corpus diferencial; 0 unsafe fuera de allowlist" }
acceptance_criteria:
  - id: AC-0236-01
    given: corpus diferencial de 10k queries validas
    when: se compara executor legacy contra vectorized
    then: resultados identicos (hash canonico JCS)
    test: test_ac_0236_01_differential_parity
  - id: AC-0236-02
    given: scan de 1M filas
    when: corre el benchmark intra-runner
    then: speedup >= 5x vs legacy
    test: test_ac_0236_02_scan_speedup
  - id: AC-0236-03
    given: vectores de dimension 1..4096 con NaN, inf y -0.0
    when: se compara SIMD vs escalar
    then: distancia bit-identica o error <= 1e-6 documentado
    test: test_ac_0236_03_simd_matches_scalar
  - id: AC-0236-04
    given: workers 1..16 sobre la misma query
    when: se ejecuta
    then: el resultado es determinista
    test: test_ac_0236_04_parallel_determinism
  - id: AC-0236-05
    given: cargo xtask check-architecture
    when: se valida el grafo
    then: ruscadb-exec solo depende de core y no de adapters
    test: test_ac_0236_05_hexagonal_guard
exit_criteria:
  - cargo test -p ruscadb --test vectorized_parity
  - criterion scan/knn con slo_gate
  - mutation >= 70% diff; Miri en crates puros
---

# SPEC-0236 — Executor vectorizado y SIMD real

## Contexto

La fachada contiene un executor fila a fila; `SPEC-0150` (simd_acceleration)
solo aporta acumuladores sin intrinsics y `SPEC-0110` un motor columnar
opcional aislado. DuckDB/DataFusion usan batches columnar + morsel-driven
parallelism; es la brecha M7 del audit.

## Propuesta

- Crate adapter `ruscadb-exec` (hexagonal: solo depende de `ruscadb-core`),
  con `Operator::next() -> Option<Batch>` y `Batch` columnar compatible con
  Arrow (validity bitmap + buffers) de 1024–4096 filas.
- El planner actual (SPEC-0201/0203) emite el árbol nuevo; el executor legacy
  queda detrás de feature flag hasta paridad completa.
- SIMD seguro con `pulp`/`wide`/multiversion cuando sea posible; si se
  requiere intrinsics, crate `ruscadb-simd` con `unsafe` presupuestado y
  tests de equivalencia por operación.
- Morsel-driven parallelism particionando por rangos de páginas con
  work-stealing y salida determinista.

## Complejidad

- Scan: O(n) lineal con vectorización; memoria O(batch × columnas).
- Join/agregación con spill delegan en SPEC-0230.

## Riesgos

- SemVer de Arrow se aísla en el crate adapter.
- Paridad diferencial continua antes de cambiar el default.
