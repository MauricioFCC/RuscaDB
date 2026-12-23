---
id: SPEC-0256
feature: otel_traces
status: implemented
maturity: real
owner: observability-team
appetite_days: 5
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/otel_real.rs
    - crates/ruscadb/src/otel.rs
    - crates/ruscadb/tests/otel_real.rs
  out_of_scope:
    - transporte gRPC/HTTP completo con dependencia obligatoria
    - colector externo en tests
    - cambiar defaults
fr:
  - { id: FR-0256-01, desc: "RuscaDB expone spans de operaciones clave y SLO gates evaluables por consumidor" }
nf:
  - { id: NF-0256-01, desc: "exporter inactivo por defecto; sin red ni dependencias nuevas en el build por defecto" }
acceptance_criteria:
  - id: AC-0256-01
    given: sin configuracion OTLP
    when: se crea el exporter y se ejecuta una operacion
    then: "no se emite nada y el comportamiento previo no cambia"
    test: test_ac_0256_01_default_exporter_is_noop
  - id: AC-0256-02
    given: un exporter habilitado o buffer de spans
    when: se ejecuta insert/query/open/close
    then: "se generan spans con trace_id/span_id/duracion y atributos de operacion"
    test: test_ac_0256_02_span_collector_records_operations
  - id: AC-0256-03
    given: una serie de duraciones y errores de operaciones
    when: se evalua el SLO configurado p99 y tasa de error
    then: "el gate devuelve cumple/no cumple con los umbrales documentados"
    test: test_ac_0256_03_slo_gate_verdict
exit_criteria:
  - cargo test -p ruscadb --test otel_real
  - cargo test -p ruscadb --lib
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0256 — Spans OTLP y gates SLO en RuscaDB

## Outcome medible

RuscaDB gana un buffer de spans opcional para operaciones de base de datos,
un punto de exportacion OTLP/JSON ya serializable y evaluadores deterministas
de SLO (p99 y tasa de error) que Misellium pueda consumir por FFI/CLI.

## Contexto (peticion de Misellium-Edge-AI)

Misellium-Edge-AI (`docs/specs/rusca-otel-real.md`, 0043) exige que el
exporter OTLP este inactivo por defecto, que existan spans de pipeline/risk y
que se evaluen SLO p99/error rate. RuscaDB ya construye el payload OTLP/JSON en
`crates/ruscadb/src/otel_real.rs` con `OtelRealExporter`, pero no recolecta
spans de operaciones ni evalua SLO.

## Propuesta

- Definir un `SpanCollector` opcional (off por defecto) con tope de spans en memoria y descarte explicito al superar el tope.
- Instrumentar puntos minimos: `open`, `insert`/`insert_many`, `query`, `update`, `delete`, `close`, sin invadir capas de dominio ni crear dependencias circulares.
- Anadir `SloGate` puro que reciba duraciones y booleanos de exito, calcule p99 y tasa de error con cuantil documentado y devuelva un veredicto tipado.
- Reutilizar `OtelExporter::export_otlp` y `OtelRealExporter`; el transporte HTTP queda como adaptador externo opcional.

## Riesgos y mitigacion

- Instrumentar demasiadas funciones multiplica overhead; limitar a fronteras publicas de `Database` y permitir desactivar con coste O(1).
- Los percentiles deben definirse con el mismo metodo que otros consumidores para no crear dos metricas distintas.

## Rollback

Revertir collector y SLO gate; el exporter previo sigue disponible y el default no cambia.
