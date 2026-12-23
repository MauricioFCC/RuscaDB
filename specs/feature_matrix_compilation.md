---
id: SPEC-0261
feature: feature_matrix_compilation
status: implemented
maturity: real
owner: storage-team
appetite_days: 3
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/Cargo.toml
    - crates/ruscadb/src/features.rs
    - crates/ruscadb/src/lib.rs
    - crates/ruscadb/src/database.rs
    - crates/ruscadb/src/views_api.rs
    - crates/ruscadb/src/cache.rs
    - crates/ruscadb/src/gc.rs
    - crates/ruscadb/src/hardening.rs
    - crates/ruscadb/src/indexes.rs
    - crates/ruscadb/src/ts_api.rs
    - crates/ruscadb/src/table_api.rs
    - crates/ruscadb/tests/feature_matrix.rs
  out_of_scope:
    - compilar toda la suite de integracion sin features default
    - features con dependencias externas fuera de default
    - cambios de rendimiento o algoritmos ANN
fr:
  - { id: FR-0261-01, desc: "La fachada ruscadb compila sin features default y con cada feature individual, y los fallbacks conservan el contrato de la API" }
nf:
  - { id: NF-0261-01, desc: "coste O(1) extra sin features opcionales; sin dependencias nuevas; API publica aditiva" }
acceptance_criteria:
  - id: AC-0261-01
    given: Cargo.toml de ruscadb con 77 features publicas y FEATURES en features.rs
    when: se comparan ambas fuentes y las implicaciones internas declaradas
    then: "el manifiesto iguala exactamente las features publicas y cada feature compuesta implica su dependencia"
    test: test_ac_0261_01_feature_manifest_and_implications
  - id: AC-0261-02
    given: una base con vectores L2 sin las features rabitq ni acorn
    when: se ejecutan search_vectors_quantized, search_vectors_bq y search_vectors_filtered
    then: "los fallbacks devuelven el mismo orden exacto y respetan el conjunto allowed"
    test: test_ac_0261_02_knn_fallbacks_preserve_contract
  - id: AC-0261-03
    given: una base con una fila borrada sin mvcc-gc-real ni page-checksums
    when: se ejecutan reap y page_fingerprint
    then: "reap purga la fila obsoleta y page_fingerprint es estable con CRC-32C equivalente"
    test: test_ac_0261_03_reap_and_fingerprint_fallbacks
exit_criteria:
  - cargo check -p ruscadb --no-default-features
  - cargo check -p ruscadb --no-default-features --features <feature>
  - cargo test -p ruscadb --test feature_matrix
  - cargo test -p ruscadb --test spec_0187_operability
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0261 — Matriz de compilacion de features y fallbacks de fachada

## Outcome medible

La libreria `ruscadb` compila con `--no-default-features` y con cada una de sus
77 features individuales (`cargo check -p ruscadb --no-default-features
--features <f>`), sin `dead_code` ni referencias a modulos gateados. Los
metodos publicos que dependian de features opcionales (`rabitq`, `acorn`,
`mvcc-gc-real`, `page-checksums`) conservan su contrato mediante fallbacks
exactos, de modo que `executor/knn.rs` y los consumidores no necesitan `cfg`.

## Contexto

La matriz de features de `crates/ruscadb/Cargo.toml` declara 77 features
publicas, pero `features.rs` exponia 71 (faltaban `arrow-flight`,
`metrics-http`, `metrics-http-tls`, `otel-http`, `pgwire-tcp`, `pgwire-tls`) y
varias features compuestas no implicaban la feature base que usan sus modulos
(`geo` -> `rtree-split`, `sync` -> `crdt-sync`, `branching` -> `cow-btree`,
`ivf-clustering` -> `ivf-pq`, `otel-real` -> `otel`, `prepared` ->
`prepared-real`). Ademas, modulos incondicionales referenciaban modulos
gateados (`database.rs`, `views_api.rs`, `cache.rs`, `gc.rs`, `hardening.rs`,
`indexes.rs`, `ts_api.rs`, `table_api.rs`) y `lib.rs` tenia un re-export sin
`cfg`.

## Propuesta

- Corregir implicaciones de features en `Cargo.toml` y completar `FEATURES`.
- Gatear campos/llamadas de vistas materializadas, query cache, snapshot
  vectorial y compresion Gorilla; re-exportar `Prepared*` solo con sus features.
- Fallbacks sin feature para KNN cuantizado (exacto), KNN filtrado (FVS),
  GC MVCC (`deleted_tx < watermark`) y `page_fingerprint` (`crc32c`).
- Gatear imports y helpers en tests de integracion (`adapters.rs`,
  `spec_0187_operability.rs`, `prepared.rs`, `otel_real.rs`,
  `materialized_views.rs`, `query_cache_db.rs`, `ts_facade.rs`).
- Anadir `tests/feature_matrix.rs` con ACs de manifiesto, implicaciones y
  fallbacks.

## Riesgos y mitigacion

- Los fallbacks cambian el algoritmo (p. ej. ANN -> exacto), no el contrato:
  los tests comparan orden y filtrado contra el oraculo exacto.
- Sin `prepared-real`, `Database::prepare` no existe: es aditivo y sigue el
  contrato de la feature `prepared` (`prepared = ["prepared-real"]`).

## Rollback

Revertir los `cfg` y los fallbacks; las features default no cambian de
comportamiento. La compilacion sin features default volveria a fallar en los
puntos listados.
