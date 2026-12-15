---
id: SPEC-0239
feature: disk_ann_scale
status: proposed
maturity: placeholder
owner: vector-team
appetite_days: 25
boundaries:
  crates: [ruscadb-vector, ruscadb-fvs, ruscadb-storage, ruscadb]
  files:
    - crates/ruscadb-vector/src/
    - crates/ruscadb-fvs/src/
    - crates/ruscadb/tests/disk_ann.rs
  out_of_scope: [GPU cuVS (fase 2), ANN distribuido]
fr:
  - { id: FR-0239-01, desc: "indice ANN en disco estilo DiskANN/Vamana: grafo en paginas + PQ en RAM para rerank; busqueda beam con budget de I/Os" }
  - { id: FR-0239-02, desc: "deletes con tombstone y consolidacion incremental (SPFresh-lite) sin rebuild total" }
  - { id: FR-0239-03, desc: "IVF-HNSW: HNSW sobre centroides IVF con nprobe calibrado automaticamente" }
  - { id: FR-0239-04, desc: "KNN ... USING DISK y metricas recall@10, qps, ios_per_query, build_secs" }
nf:
  - { id: NF-0239-01, desc: "SIFT1M recall@10 >= 0.95 con QPS competitivo vs LanceDB en la misma maquina" }
  - { id: NF-0239-02, desc: "10M vectores dim 768 en 8 GiB RAM sin OOM; build 1M <= 10 min en 8 cores" }
  - { id: NF-0239-03, desc: "formato versionado con checksum; corrupcion -> error tipado y fallback a scan exacto" }
acceptance_criteria:
  - id: AC-0239-01
    given: 10M vectores con budget de 8 GiB
    when: se ejecuta KNN USING DISK
    then: recall@10 >= 0.90 y RSS <= budget
    test: test_ac_0239_01_disk_ann_budget
  - id: AC-0239-02
    given: un borrado del 20% seguido de consolidacion
    when: se consulta por KNN
    then: no aparecen ids borrados y recall >= 0.93
    test: test_ac_0239_02_tombstone_consolidation_recall
  - id: AC-0239-03
    given: IVF-HNSW con nprobe calibrado
    when: se compara con HNSW plano
    then: recall@10 >= 0.95 con I/O de disco incremental o mejor
    test: test_ac_0239_03_ivf_hnsw_calibration
  - id: AC-0239-04
    given: el harness ann-benchmarks
    when: se genera el reporte
    then: JSON recall-QPS versionado en benches/baselines/ann/
    test: test_ac_0239_04_ann_benchmarks_report
exit_criteria:
  - cargo test -p ruscadb --test disk_ann
  - ann-benchmarks SIFT1M/GloVe con slo_gate
  - cargo xtask trace / contract / audit
---

# SPEC-0239 — ANN a escala: DiskANN/SPFresh e IVF-HNSW

## Contexto

Ya existen HNSW + RaBitQ + ACORN + IVF-PQ y build paralelo con NN-descent
(SPEC-0216), y persistencia por snapshot `RHNSW1` (SPEC-0173). Faltan índices
que no quepan en RAM (DiskANN/Vamana), borrados incrementales (SPFresh-lite),
IVF-HNSW y un harness público de recall-QPS; el audit M10 lo señala como
brecha frente a LanceDB a 10B.

## Propuesta

- Formato de grafo en páginas (Vamana) con neighbor lists enlazadas y PQ en
  RAM para rerank; beam search con presupuesto de I/Os y `USING DISK`.
- Tombstones + consolidación por segmentos al estilo SPFresh.
- IVF-HNSW: índice HNSW sobre centroides y `nprobe` calibrado con sample.
- Reporte reproducido con ann-benchmarks (SIFT1M/GloVe) y baseline versionada.

## Complejidad

- Query: O(ef × log N) en RAM o O(beam × grado) I/Os en disco.
- Espacio: O(N × (PQ + vecinos)); presupuesto de RAM configurable.

## Riesgos

- Latencia de página en Windows: usar buffers y lecturas agrupadas; tolerar
  presupuesto de I/Os configurable.
- Compatibilidad de formato con `RHNSW1` existente: nuevo header versionado.

## Fuera de alcance

GPU (cuVS/CAGRA) como adapter opcional de fase 2; ANN distribuido.
