# Auditoría de specs faltantes y viabilidad (2026-12-02)

> Pregunta: tras implementar SPEC-0215..0221, ¿quedan specs faltantes y cuáles
> son viables? Este informe separa **huecos de implementación** de
> **follow-ups fuera de alcance** ya declarados por las specs.

## Método

1. `cargo xtask check-specs`, `trace`, `contract`, `audit`: estado real de las
   216 specs y 738 ACs.
2. Búsqueda de marcadores de alcance en código y specs: `no soportado`,
   `unimplemented`, `fuera de alcance`, `sin credenciales`, `pendiente`.
3. Contraste con `docs/RuscaDB-gap-register.md`, `docs/RuscaDB-backlog.md` y
   `docs/RuscaDB-roadmap.md`.
4. Veredicto KISS: se propone spec solo si `Δquality > 0 ∧ Δcost < 0` o si hay
   un gate/seguridad que lo exige; infraestructura externa queda opt-in.

## Estado verificado

```text
check-specs: 216 specs, 216 implemented, 0 proposed, 0 stub
trace:       738 ACs
audit:       0 ACs sin test, 0 todo!/unimplemented!
```

**No hay una feature del core sin spec.** Todas las features declaradas en
`crates/ruscadb/Cargo.toml` aparecen mencionadas en al menos una spec. Los
`unimplemented` restantes son métodos opcionales de Flight (handshake,
list_flights, poll, actions, exchange) y límites declarados, no features del
core.

## Follow-ups sin spec dedicada

| # | Gap | Evidencia | Spec necesaria | Viabilidad | Veredicto |
|---|---|---|---|---|---|
| 1 | Cursores fase 2 (locator página/slot, `O(n)` total) | `specs/resumable_cursor.md` fase 2 | Sí, pequeña | **Alta** | Hacer primero; KISS y medible |
| 2 | Spill RIGHT/FULL (hoy RIGHT/FULL caen a memoria) | `join.rs` + `join/spill.rs` | Extensión de SPEC-0218 | **Alta** | Viable; reutiliza particiones |
| 3 | pgwire auth/TLS | `pgwire_tcp.rs`, SPEC-0220 lo delega | Sí, media | **Alta** | Viable con rustls; fail-closed |
| 4 | `CAST`/`CONCAT` SQL | roadmap Ola 19 lo deja fuera | Sí, media | **Alta** | Viable; parser + evaluador |
| 5 | Streaming JOIN/agregados/ORDER BY | `execute_stream` rechaza formas materializantes | Sí, grande | **Media** | Viable por fases con spill |
| 6 | JOIN 3+ tablas y no-equi | parser limita a 2 tablas + igualdad | Sí, grande | **Media** | Viable con planner/operadores |
| 7 | Subconsultas correlacionadas/LATERAL | `executor/subquery.rs` lo declara fuera | Sí, grande | **Media** | Viable; requiere contexto por fila |
| 8 | S3 real (SigV4) | `s3_backup.rs` solo puerto + local | Sí, media | **Media** | Viable con `object_store`; credenciales externas |
| 9 | KMS AWS/GCP | `kms.rs` trait + local + fail-closed | Sí, media | **Media** | Viable; adapter externo |
| 10 | ONNX runtime (`ort`) | `onnx.rs` solo MLP puro | Sí, media | **Media/baja** | Dependencia pesada; no KISS para el core |
| 11 | Flight SQL prepared/catálogo | `flight.rs` implementa Flight core, no SQL | Sí, grande | **Media** | Viable; protobuf/actions adicionales |
| 12 | WASM `wasm-opt`/release + OPFS multi-tab | `bindings/browser` usa VFS en memoria + IDB | Sí, pequeña/media | **Alta** | Viable; rendimiento/persistencia |
| 13 | Lance real | `lance_format.rs` es `RLNC1`, no Lance | Sí, media | **Baja/media** | Requiere crate `lance`; adapter |
| 14 | `LIVE SELECT` | roadmap lo deja fuera | Sí, grande | **Baja/media** | Requiere pub/sub y backpressure |
| 15 | `MERGE` SQL:2003 | roadmap fuera de alcance | Sí, media | **Media** | Viable; parser + executor |
| 16 | Multi-writer / async commit | single-writer + group commit actual | Sí, grande | **Baja** | Cambio arquitectónico; medir antes |
| 17 | zstd en columnar físico | backlog; hoy ALP/FOR | Sí, pequeña | **Media** | Viable; formato versionado |
| 18 | Auditoría PQC externa | SPEC-0221 evidence harness; falta sign-off | No es código | **No aplica** | Acción operativa, no spec |

## Recomendación KISS (orden)

1. **Cursores fase 2** (SPEC-0222): menor coste, elimina el `O(N)` por fetch.
2. **RIGHT/FULL spill** (extensión 0218): completa la semántica de memoria.
3. **pgwire auth/TLS** (SPEC-0223): cierra la superficie de red ya abierta.
4. **`CAST`/`CONCAT`** (SPEC-0224): paridad SQL básica, sin dependencias.
5. **Streaming JOIN/agregados/ORDER BY** (SPEC-0225): solo con spill y
   operadores con estado; es la más cara y debe ir por fases.

## No viables ahora (y por qué)

- **S3/KMS/ONNX reales**: dependen de credenciales, runtime nativo o servicios;
  el puerto y el fail-closed ya existen. Se inyectan como adapters, no se
  meten en el core.
- **Lance real**: el formato actual es propio y estable; cambiarlo exige
  migración y una dependencia pesada.
- **LIVE SELECT / multi-writer**: requieren semántica de suscripción o
  coordinación multi-proceso; no son un cambio KISS.
- **Auditoría PQC externa**: es un contrato con un auditor, no una feature de
  código; el paquete reproducible ya está.

## Criterio de aceptación para crear una spec nueva

- ACs testeables y oráculo congelado.
- Complejidad antes→después (`O(·)`) y memoria acotada.
- Sin credenciales ni red por defecto.
- Gate de regresión (test + bench) y rollback.
- Si no cumple, se queda como follow-up documentado, no como stub vacío.
