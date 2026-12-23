---
id: SPEC-0260
feature: ts_materialized
status: implemented
maturity: real
owner: storage-team
appetite_days: 5
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/ts_aggregates.rs
    - crates/ruscadb/src/ts_advanced.rs
    - crates/ruscadb/src/ts_retention.rs
  out_of_scope:
    - SQL de ventanas completo
    - compresion Gorilla/Alp nueva
    - retencion de tablas no time-series
fr:
  - { id: FR-0260-01, desc: "RuscaDB persiste agregados continuos OHLCV por tabla/serie y aplica retencion/downsampling configurables" }
nf:
  - { id: NF-0260-01, desc: "actualizacion incremental O(log B) por punto; sin cambiar el default de retencion; memoria acotada" }
acceptance_criteria:
  - id: AC-0260-01
    given: puntos de barras NT8/MT5 con timestamps y OHLCV
    when: se ingieren en la definicion de agregado continua
    then: "los buckets OHLCV coinciden con el calculo batch y conservan volumen"
    test: test_ac_0260_01_ohlcv_matches_batch
  - id: AC-0260-02
    given: un agregado con TTL/retencion configurado
    when: se insertan puntos antiguos y nuevos
    then: "los antiguos se comprimen/downsamplean segun la politica y los nuevos quedan intactos"
    test: test_ac_0260_02_retention_downsample_policy
  - id: AC-0260-03
    given: reabrir la base tras persistir el agregado
    when: se consulta la serie agregada
    then: "los buckets persistidos y su estado de retencion sobreviven al reopen"
    test: test_ac_0260_03_aggregate_survives_reopen
exit_criteria:
  - cargo test -p ruscadb --test ts_aggregates
  - cargo test -p ruscadb --test ts_advanced
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0260 — Agregados continuos persistidos con retencion y downsampling

## Outcome medible

`ContinuousAggregate` y `Downsampler` dejan de ser utilidades en memoria:
RuscaDB ofrece una definicion persistida de agregado OHLCV por serie,
actualizacion incremental y una politica de retencion/downsampling aplicable al
cerrar/abrir, lista para consumo de features de Misellium.

## Contexto (peticion de Misellium-Edge-AI)

Misellium-Edge-AI (`docs/specs/rusca-timeseries-aggregates.md`, 0056) pide
ingesta de barras NT8/MT5 en `ruscadb-ts`, agregados OHLCV continuos, retencion
y downsampling. RuscaDB ya tiene `ContinuousAggregate` (media/min/max por
bucket), `Downsampler` y `RetentionPolicy`/`TsPoint` en `ts_retention.rs`, pero
son piezas en memoria sin definicion persistida en `Database` ni integracion
OHLCV.

## Propuesta

- Definir `OhlcvBucket` (open/high/low/close/volume/count) y una variante persistible de agregado que actualice en O(1) el bucket actual; `ContinuousAggregate` existente no cambia su API de medias.
- Anadir a `Database` alta/baja/consulta de definiciones de agregado y aplicacion incremental de puntos desde una tabla/serie.
- Integrar `RetentionPolicy` para buckets vencidos: retener resumen downsampleado y eliminar detalle segun la configuracion; documentar que el default es no borrar.
- Serializar definiciones/buckets con formato versionado y probar round-trip/reopen; sin nuevas dependencias.

## Riesgos y mitigacion

- El almacenamiento de buckets no debe crecer sin limite: la retencion debe ser opt-in y reportar cuantos buckets se compactaron.
- OHLCV y media son agregados distintos; no mezclar sus contratos ni romper `test_ac_0145_01_continuous_aggregate`.

## Rollback

Revertir la definicion persistida y la retencion; `ContinuousAggregate`/`Downsampler` siguen disponibles como antes.
