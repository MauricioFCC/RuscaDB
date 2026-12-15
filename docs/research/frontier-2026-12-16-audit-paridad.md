# Auditoría de paridad 2026-12-16 — análisis contra el repositorio y specs generadas

> **Nota de cierre (2026-12-16)**: las 24 specs propuestas en este informe se
> implementaron en el mismo ciclo (status: implemented, maturity: real), con
> 84 ACs trazados y gates verdes.

> **Fuente analizada**: auditoría externa “RuscaDB — Auditoría técnica,
> comparativa de frontera y plan de paridad” (16-dic-2026).
>
> **Este documento** contrasta esa auditoría con el estado real de
> `feat/heavy-gaps` (HEAD `9d6fea5`), identifica qué huecos siguen abiertos y
> mapea cada uno a una spec `proposed` con ACs planificados.
>
> **Fecha**: 2026-12-16. **Alcance**: solo análisis y specs; no se implementa
> código de producto en este corte.

## 1. Veredicto

La auditoría acierta en la tesis (profundidad de runtime, evidencia y
distribución antes que más features) y en la mayoría de brechas. Sin embargo,
**parte de sus cifras y varios “faltantes” están desactualizados** frente a
esta rama:

- La auditoría parte de 208 specs / 707 ACs / 23 crates. El repositorio real
  en `9d6fea5` tiene **24 crates, 223 specs `implemented/real` y 760 ACs
  implementados trazados** (más los 4 ACs de SPEC-0228 ya integrados).
- Varios ítems que la auditoría lista como ausentes ya tienen spec
  implementada, aunque sea parcial o mínima (ver §3).

Por tanto, las specs propuestas se han **deduplicado** contra lo existente y
se han renumerado (ver §4): la auditoría proponía `SPEC-0214..0221`, pero esos
IDs ya están ocupados en esta rama (`0214` size ratchet, `0215` WASM prepared,
`0216` HNSW paralelo, `0217` cursor, `0218` hash join spill, `0219` Flight,
`0220` adapters, `0221` auditoría PQC). Los IDs nuevos son **SPEC-0229 ..
SPEC-0252**.

## 2. Metodología

1. Inventario de `specs/*.md` (223 implementadas), features y ficheros de
   implementación (`crates/*/src`).
2. Contraste ítem por ítem de M1–M22 de la auditoría contra specs existentes,
   `docs/MVP.md`, `docs/RuscaDB-backlog.md` y `docs/RuscaDB-gap-register.md`.
3. Verificación puntual en código (`grep`) de los puntos dudosos:
   `begin_concurrent` solo en `ConcurrentTxnManager` (no en la fachada),
   parser con `Option<JoinClause>` único y `OrderBy` simple, sin
   `zone_map`/`bloom`/`FSST`/`cdc`/`live_select`, `async_io` sin io_uring/IOCP,
   `onnx` limitado a MLP puro, `sync` solo con checkpoint LSN/epoch.
4. Generación de specs `proposed` con `maturity: placeholder`, FRs, NF y ACs
   con `test_ac_XXXX_NN_*` planificados.
5. Ajuste de gates: `xtask trace` y `xtask audit` exigen tests existentes solo
   para specs `implemented`; las `proposed` declaran tests planificados sin
   romper T1.

## 3. Qué ya existía (auditoría parcialmente stale)

| Ítem auditoría | Cobertura real en el repo | Decisión |
|---|---|---|
| M2 spill | Join spill INNER/LEFT/RIGHT/FULL (SPEC-0218, 0223), top-k ORDER BY con LIMIT (0226), cursores reanudables (0217, 0222), streaming simple (0210) | Spec nueva solo para lo que falta: sort externo, agg spill, keyset |
| M3 concurrencia | `ConcurrentTxnManager` con first-committer-wins (SPEC-0131) pero **sin cablear a `Database`**; lock exclusivo single-writer (0076) | Specs 0231 (fachada) y 0232 (multi-proceso) |
| M4 release | Pipeline, checklist, assets/SBOM dry-run (0089, 0208, 0213); sin tag ni crates.io | Spec 0233 |
| M5 benchmarks | Benchmarks sintéticos y gate de regresión (0198); sin datasets macro ni comparativa | Spec 0234 |
| M6 índices derivados | Rebuild-from-rows en reap (0101), snapshot HNSW `RHNSW1` (0173), HNSW paralelo NN-descent (0216), reclamación por épocas (0195/0196) | Spec 0235 (persistencia incremental) |
| M7 executor vectorizado | `simd_acceleration` sin intrinsics (0150), `columnar_engine` aislado (0110); sin crate executor por lotes | Spec 0236 |
| M8 SQL | CTE/ventanas/subconsultas no correlacionadas/set-ops (0161–0165), join reordering (0153), CAST/CONCAT (0225); parser con **1 join y ORDER BY de 1 clave** | Spec 0237 |
| M9 async I/O | `async_io` en memoria sin runtime (0151) | Spec 0238 |
| M10 ANN | HNSW+RaBitQ+ACORN+iFVS+IVF-PQ, persistencia snapshot y build paralelo; **sin** DiskANN/SPFresh ni IVF-HNSW | Spec 0239 |
| M11 IA | ONNX MLP puro (0111), embeddings estáticos (0083), reranker diferido (0072) | Spec 0240 |
| M12 HTAP | Columnar básico (0110), zstd/Gorilla/ALP/FastLanes; **sin** zone maps, bloom, FSST ni compactación fila→columnar | Spec 0241 |
| M13 observabilidad | Prometheus HTTP+TLS (0119/0197/0202), OTel JSON/HTTP parcial (0155/0220); **sin** gRPC ni histogramas por operador | Spec 0242 |
| M14 CDC/replica | `sync` mínimo con checkpoint (0138), CRDT LWW/VC (0139), backup incremental; **sin** stream CDC ni réplica embebida | Spec 0243 |
| M15 IVM/LIVE | Vistas materializadas con refresh manual (0149), continuous aggregates (0145); **sin** deltas ni suscripciones | Spec 0244 |
| M16 DST | Crash-harness (0056), loom (0118), diferencial (0091), fuzzing (0042); **sin** DST, Elle-lite, sqllogictest ni TLA+ | Spec 0245 |
| M17 grafo declarativo | RELATE/TRAVERSE y algoritmos de grafo (0185, 0193); **sin** MATCH/GQL ni WCOJ | Spec 0246 |
| M18 bindings | C-ABI/Python/Node/WASM/MCP con conformance (0196, 0211, 0215); **sin** Go/Java/.NET, DB-API 2.0 ni prebuilds | Spec 0247 |
| M19 docs EN/site | Backlog lo marca diferido | Spec 0248 |
| M20 seguridad | `kms` trait/local (0143, 0220), harness PQC (0221); **sin** AWS/GCP real, Sigstore/SLSA, Scorecard ni OSS-Fuzz | Specs 0250 y 0251 |
| M21 pgwire/branching | **pgwire TCP + auth/TLS ya implementado** (0127, 0220, 0224); branching solo `fork` (0139); **sin** ATTACH read-only ni merge/rebase | Spec 0252 |
| M22 gobernanza | Ausente | Spec 0249 |

## 4. Specs propuestas generadas (SPEC-0229 .. SPEC-0252)

Todas con `status: proposed`, `maturity: placeholder`, ACs con test
planificado y prioridad alineada con las olas del audit.

| ID | Feature / archivo | M | Prioridad | ACs |
|---|---|---|---|---|
| SPEC-0229 | `encrypted_wal_checkpoint` (`encrypted_wal_checkpoint.md`) | M1 | P0 | 4 |
| SPEC-0230 | `spill_to_disk` (`spill_to_disk.md`) | M2 | P0 | 4 |
| SPEC-0231 | `concurrent_writers_facade` (`concurrent_writers_facade.md`) | M3 | P0 | 4 |
| SPEC-0232 | `multi_process_shared_wal` (`multi_process_shared_wal.md`) | M3b | P0 | 3 |
| SPEC-0233 | `release_v010_distribution` (`release_v010_distribution.md`) | M4 | P0 | 4 |
| SPEC-0234 | `macro_benchmarks_public` (`macro_benchmarks_public.md`) | M5 | P0 | 4 |
| SPEC-0235 | `incremental_index_persistence` (`incremental_index_persistence.md`) | M6 | P0 | 3 |
| SPEC-0236 | `vectorized_executor` (`vectorized_executor.md`) | M7 | P1 | 5 |
| SPEC-0237 | `sql_completeness` (`sql_completeness.md`) | M8 | P1 | 4 |
| SPEC-0238 | `async_io_native` (`async_io_native.md`) | M9 | P1 | 3 |
| SPEC-0239 | `disk_ann_scale` (`disk_ann_scale.md`) | M10 | P1 | 4 |
| SPEC-0240 | `ai_runtime_ort` (`ai_runtime_ort.md`) | M11 | P1 | 3 |
| SPEC-0241 | `htap_columnar_storage` (`htap_columnar_storage.md`) | M12 | P1 | 4 |
| SPEC-0242 | `observability_otlp_full` (`observability_otlp_full.md`) | M13 | P1 | 4 |
| SPEC-0243 | `cdc_embedded_replica` (`cdc_embedded_replica.md`) | M14 | P1 | 3 |
| SPEC-0244 | `incremental_view_live_select` (`incremental_view_live_select.md`) | M15 | P1 | 3 |
| SPEC-0245 | `dst_harness` (`dst_harness.md`) | M16 | P1 | 5 |
| SPEC-0246 | `gql_match_wcoj` (`gql_match_wcoj.md`) | M17 | P2 | 3 |
| SPEC-0247 | `bindings_ecosystem` (`bindings_ecosystem.md`) | M18 | P2 | 3 |
| SPEC-0248 | `docs_en_mdbook` (`docs_en_mdbook.md`) | M19 | P2 | 3 |
| SPEC-0249 | `governance_public` (`governance_public.md`) | M22 | P2 | 2 |
| SPEC-0250 | `supply_chain_security` (`supply_chain_security.md`) | M20 | P2 | 3 |
| SPEC-0251 | `kms_cloud_adapters` (`kms_cloud_adapters.md`) | M20 | P2 | 3 |
| SPEC-0252 | `attach_readonly_branching` (`attach_readonly_branching.md`) | M21 | P2 | 3 |

**Total**: 24 specs propuestas, **84 ACs planificados**. Sumadas a las 223
implementadas: 247 specs y 844 ACs declarados (760 implementados trazados +
84 planificados).

## 5. Olas recomendadas (adaptadas a esta rama)

| Ola | Specs | Criterio de salida |
|---|---|---|
| A — durabilidad y evidencia | 0229, 0233, 0234 | WAL cifrado acotado; crates.io/release real; reporte macro vs SQLite/Turso/DuckDB/LanceDB |
| B — escala y concurrencia | 0230, 0231, 0232, 0235 | 10× RAM sin OOM; c=8 writers ≥3×; 1 writer + N lectores cross-proceso; reopen O(segmentos) |
| C — motor | 0236, 0237, 0238 | scan ≥5×; TPC-H SF10 completo; io_uring/IOCP reales |
| D — IA y fiabilidad | 0239, 0240, 0241, 0245 | recall-QPS competitivo 1M–10M; DST 10⁶ ops × seeds sin anomalías; sqllogictest subset publicado |
| E — ecosistema | 0242–0244, 0246–0252 | adopción externa, docs EN, auditoría y cadena de suministro |

## 6. Cambios de tooling para soportar specs propuestas

- `xtask trace`: solo exige tests existentes para specs `implemented`; las
  `proposed` pueden declarar tests planificados (`test_ac_*`).
- `xtask audit`: el chequeo de tests declarados aplica solo a `implemented`.
- Test de regresión en `crates/xtask/src/trace.rs` con fixture temporal.
- Contrato K1/K2/K3 sin cambios: los marcadores `@spec` siguen resolviendo
  contra ACs declarados y K3 solo aplica a `implemented`.

## 7. Lo no generado y por qué

- **AMPLIAR implementación**: fuera de alcance de esta tarea; las specs son
  `proposed` con tests planificados, sin stubs ni `todo!`.
- **Operaciones no-código** (publicar tag/crates.io, contratar auditoría
  externa, firmar): quedan como ACs/hitos operativos dentro de SPEC-0233,
  SPEC-0250 y SPEC-0249; no se ejecutan aquí.
- **TPC-C / LDBC SNB completos, GPU CUDA**: explícitamente fuera de alcance
  en SPEC-0234/0239; se dejan como follow-ups.

## 8. Evidencia (gates)

```text
check-specs: 247 specs (223 implemented + 24 proposed), 223 real + 24 placeholder
trace:       760 AC implementados trazados
contract:    OK
audit:       844 ACs (760 implementados + 84 propuestos), 0 tests implementados sin funcion
docs:        44+ ficheros, 0 enlaces rotos
```
