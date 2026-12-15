---
id: SPEC-0234
feature: macro_benchmarks_public
status: proposed
maturity: placeholder
owner: perf-team
appetite_days: 12
boundaries:
  crates: [ruscadb, ruscadb-vector, ruscadb-graph, xtask]
  files:
    - benches/macro/
    - scripts/bench_compare.py
    - crates/xtask/src/bench.rs
    - docs/release-benchmarks.md
  out_of_scope: [TPC-C completo, LDBC SNB full, GPU, red en CI]
fr:
  - { id: FR-0234-01, desc: "suite macro: OLTP speedtest1-style, TPC-H SF1/SF10 (Q1,Q3,Q6,Q9,Q18), ClickBench-subset, ann-benchmarks SIFT1M/GloVe, ingest 1M/10M, LDBC-lite" }
  - { id: FR-0234-02, desc: "harness comparativo misma maquina vs SQLite, Turso, DuckDB y LanceDB con JSON/Markdown versionado (hardware, toolchain, flags, seeds, CV)" }
  - { id: FR-0234-03, desc: "cargo xtask bench-macro --vs ... con --dry-run offline y publicacion como asset de release" }
  - { id: FR-0234-04, desc: "gate alert-only de regresion P95 <= +5% vs baseline versionada (extiende SPEC-0059)" }
nf:
  - { id: NF-0234-01, desc: "reproducibilidad: semilla fija y CV reportado; sin red en CI (fixtures locales)" }
  - { id: NF-0234-02, desc: "tiempo total de la suite <= 60 min en modo T3" }
acceptance_criteria:
  - id: AC-0234-01
    given: el harness macro y fixtures locales
    when: se ejecuta con --dry-run
    then: valida workload y esquema JSON sin ejecutar ni usar red
    test: test_ac_0234_01_macro_dry_run
  - id: AC-0234-02
    given: dos corridas de la misma build
    when: se aplica el gate A-A
    then: cero falsos positivos de regresion
    test: test_ac_0234_02_aa_calibration
  - id: AC-0234-03
    given: un reporte generado
    when: lo consume check_release_checklist.py
    then: incluye hardware, seed y CV y parsea sin errores
    test: test_ac_0234_03_report_schema
  - id: AC-0234-04
    given: ingest de 1M filas con politica fsync explicita
    when: corre el bench
    then: publica rows/s y p50/p99 de commit
    test: test_ac_0234_04_ingest_metrics
exit_criteria:
  - cargo test -p xtask bench
  - scripts/bench_compare.py --dry-run
  - publicacion del reporte en release
---

# SPEC-0234 — Benchmarks macro públicos y reproducibles

## Contexto

SPEC-0198 cubre benchmarks sintéticos pequeños (KNN 2k×16, grafos y SQL) con
gate de regresión, pero deja fuera datasets reales y la comparación con otros
motores. `docs/release-benchmarks.md` solo publica KNN sintético top-5. Sin
números macro reproducibles no hay credibilidad frente a SQLite, Turso,
DuckDB y LanceDB.

## Workloads

1. **OLTP** speedtest1-style: point read/write, range scan, transacciones.
2. **Analítico**: TPC-H SF1 y SF10 (subset Q1,Q3,Q6,Q9,Q18).
3. **ClickBench-subset**: scan/agg/filter sobre Arrow IPC.
4. **Vector**: ann-benchmarks SIFT1M y GloVe-100 (recall@10 vs QPS).
5. **Ingest**: 1M/10M filas con group commit (rows/s y p50/p99).
6. **Grafo**: LDBC-lite BFS 1..3 saltos y RELATE.

## Harness

- Ejecutable por motor en la misma máquina y misma política de fsync/caché.
- Reporte JSON + Markdown con commit, hardware, toolchain, flags, seeds y CV.
- `--dry-run` offline valida fixtures; la comparación real corre en nightly o
  release, nunca en PR compartido.

## Objetivos honestos iniciales

- Point-read <= 1.5× SQLite; scan analítico <= 2–3× DuckDB (no ganarle);
  recall-QPS Pareto-competitivo vs LanceDB en 1M–10M; ingest >= 100k filas/s
  con group commit.

## Riesgos

- Datasets grandes no se versionan: descarga por script con checksum y cache
  local; CI usa fixtures pequeños equivalentes.
