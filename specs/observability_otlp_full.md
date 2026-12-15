---
id: SPEC-0242
feature: observability_otlp_full
status: proposed
maturity: placeholder
owner: platform-team
appetite_days: 10
boundaries:
  crates: [ruscadb, ruscadb-core]
  files:
    - crates/ruscadb/src/otel_real.rs
    - crates/ruscadb/src/observability.rs
    - crates/ruscadb/tests/observability_otlp.rs
  out_of_scope: [Jaeger exporter, Prometheus remote write, SaaS externos]
fr:
  - { id: FR-0242-01, desc: "transporte OTLP HTTP y gRPC real para spans/metricas con feature opt-in y timeouts/reintentos acotados" }
  - { id: FR-0242-02, desc: "histogramas p50/p95/p99 por operador (scan, join, agg, sort, knn) y por query" }
  - { id: FR-0242-03, desc: "tracing por query con spans jerarquicos (plan, operadores, WAL, checkpoint) exportables o locales en buffer" }
  - { id: FR-0242-04, desc: "sin red por defecto: exporter solo se activa por config y falla cerrado sin panics" }
nf:
  - { id: NF-0242-01, desc: "overhead <= 5% con exporter apagado; buffer acotado sin crecimiento ilimitado" }
  - { id: NF-0242-02, desc: "sin secretos ni datos de filas en spans; headers solo por env/inyeccion" }
acceptance_criteria:
  - id: AC-0242-01
    given: un recolector OTLP HTTP local de pruebas
    when: se exportan spans y metricas
    then: el servidor recibe payloads OTLP validos y el exporter reporta exito
    test: test_ac_0242_01_otlp_http_roundtrip
  - id: AC-0242-02
    given: un recolector gRPC local de pruebas
    when: se exporta un lote
    then: el lote expone status tipado en error o exito
    test: test_ac_0242_02_otlp_grpc_roundtrip
  - id: AC-0242-03
    given: queries con join/agg/sort/scan
    when: se consultan las metricas por operador
    then: p50/p95/p99 aparecen con conteos correctos
    test: test_ac_0242_03_per_operator_histograms
  - id: AC-0242-04
    given: exporter apagado o recolector caido
    when: se ejecutan queries
    then: no hay panics, la latencia no empeora > 5% y se registra error acotado
    test: test_ac_0242_04_exporter_fail_closed
exit_criteria:
  - cargo test -p ruscadb --test observability_otlp
  - bench overhead on/off
  - cargo xtask trace / contract / audit
---

# SPEC-0242 — Observabilidad OTLP completa y métricas por operador

## Contexto

`SPEC-0119` (metrics Prometheus), `SPEC-0155` (OTLP JSON básico) y
`SPEC-0220`/`otel_http` (exporter HTTP) son parciales: `otel_real` deja fuera
OTLP gRPC y Prometheus remote write, y no hay histogramas por operador ni
trazas de query completas. El audit M13 pide observabilidad completa.

## Propuesta

- Exporter OTLP con transporte HTTP/protobuf y gRPC opcionales (features
  separadas), cola acotada y reintentos con backoff.
- Instrumentación en operadores (`scan`, `join`, `agg`, `sort`, `knn`) con
  histogramas de latencia y contadores de filas; spans anidados por query.
- Fallback local: buffer circular de spans y logs si no hay exporter.
- Reglas de privacidad: sin valores de filas, sin credenciales en
  atributos.

## Complejidad

- Cada `record` O(1) sobre histograma/buffer; memoria O(buffer + cola).
- Exportación en background (thread dedicado opcional) sin bloquear queries.

## Riesgos

- Contención de locks en métricas calientes: usar atómicos/celda por shard.
- `rustls`/gRPC pesan en binario: features opt-in y no en default.
