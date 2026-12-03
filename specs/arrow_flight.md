---
id: SPEC-0219
feature: arrow_flight
status: proposed
maturity: stub
owner: interop-team
appetite_days: 12
boundaries:
  crates: [ruscadb, ruscadb-ffi]
  files:
    - crates/ruscadb/src/flight.rs
    - crates/ruscadb/src/arrow_columnar.rs
    - crates/ruscadb/Cargo.toml
    - crates/ruscadb/tests/flight.rs
  out_of_scope:
    - Flight SQL completo (metadata de catálogo, transacciones)
    - autenticación OIDC/JWT
    - TLS propio (se delega en rustls/config)
    - sustituir pgwire o MCP
fr:
  - { id: FR-0219-01, desc: "feature arrow-flight opcional sirve GetFlightInfo/GetSchema/DoGet sobre una tabla" }
  - { id: FR-0219-02, desc: "DoPut ingiere RecordBatch con esquema Arrow y devuelve rows_ingested" }
  - { id: FR-0219-03, desc: "subset Flight SQL: prepared statement con handle opaco y execute por DoPut/DoGet" }
  - { id: FR-0219-04, desc: "límites de batch, timeout y cancelación; errores Flight tipados" }
nf:
  - { id: NF-0219-01, desc: "feature off por defecto; cero red y cero dependencias nuevas en el binario base" }
  - { id: NF-0219-02, desc: "TLS/auth delegados a un adapter; fail-closed si la config exige TLS y no está" }
  - { id: NF-0219-03, desc: "memoria O(batch), streaming de RecordBatch sin materializar la tabla" }
acceptance_criteria:
  - id: AC-0219-01
    given: una tabla y un servidor Flight en loopback
    when: un cliente hace DoGet
    then: recibe los mismos RecordBatch/filas y esquema
    test: test_ac_0219_01_flight_roundtrip
  - id: AC-0219-02
    given: una petición Flight sin TLS cuando la config exige TLS
    when: se conecta
    then: falla cerrada sin filtrar datos
    test: test_ac_0219_02_flight_tls_fail_closed
  - id: AC-0219-03
    given: un prepared statement Flight SQL creado con ActionCreatePreparedStatement
    when: se ejecuta con DoPut y se hace DoGet
    then: devuelve filas y el handle se puede reutilizar/cerrar
    test: test_ac_0219_03_flight_prepared
  - id: AC-0219-04
    given: un DoPut con un batch mayor que el límite
    when: se ingiere
    then: se rechaza con error tipado y no se aplica parcialmente
    test: test_ac_0219_04_flight_batch_limit
exit_criteria:
  - cargo test -p ruscadb --features arrow-flight --test flight
  - cargo xtask trace / contract / audit verdes
  - prueba de interoperabilidad con un cliente Flight estándar (pyarrow)
rollback:
  - desactivar `arrow-flight`; el crate queda sin red y sin tonic
sandbox:
  - cargo test -p ruscadb --features arrow-flight --test flight
---
# SPEC-0219 — Arrow Flight / Flight SQL (subset)

## Contexto

La ingesta Arrow IPC stream/file ya existe, pero no hay RPC de red para
interoperar con DataFusion, DuckDB, pyarrow o ADBC. Arrow Flight estandariza
`GetFlightInfo`/`DoGet`/`DoPut` con streams de `RecordBatch`; Flight SQL añade
prepared statements con handles opacos. Esta spec define un subset opt-in;
**no se implementa en este corte** porque introduce servidor/red y una
dependencia pesada, fuera del core embebido KISS.

Fuentes: Arrow Flight RPC, Arrow Flight SQL. Ver
`docs/research/frontier-2026-12-02-heavy-gaps.md` (H7).

## Superficie

Feature `arrow-flight = ["arrow", "tonic", "prost"]`, off por defecto. Módulo
`flight.rs` con servidor y cliente de test; no sustituye pgwire/MCP.

Fuera de alcance: metadata completa de catálogo, transacciones Flight SQL,
OIDC/JWT y TLS propio.

## Notas de diseño

### Endpoints

| RPC | Uso | Respuesta |
|---|---|---|
| `GetFlightInfo` | describir un ticket/query | `FlightInfo` con schema y endpoints |
| `GetSchema` | esquema de tabla/query | `Schema` Arrow |
| `DoGet` | leer filas | stream de `FlightData`/`RecordBatch` |
| `DoPut` | ingerir filas | `PutResult` con `rows_ingested` |
| `DoAction` | create/close prepared | handle opaco |

### Flight SQL subset

- `ActionCreatePreparedStatementRequest` → handle opaco + schema de resultado.
- `CommandPreparedStatementQuery` con `DoPut` para bind y `DoGet` para filas.
- `ActionClosePreparedStatementRequest` libera el handle (LRU acotada).
- Handles con generación y expiración; un handle viejo falla cerrado.

### Seguridad

- Servidor solo se enlaza a loopback por defecto; para red, config explícita.
- TLS obligatorio si `require_tls=true`; sin TLS, fail-closed.
- Auth por adapter (token/mTLS) fuera del core; sin credenciales en repo.
- Límites de batch, timeout y cancelación para evitar DoS.

## Complejidad

```text
DoGet: O(filas) streaming, memoria O(batch)
DoPut: O(filas) por batch, memoria O(batch)
prepared: O(|SQL|) una vez + O(bind)
```

## Invariantes

- El binario base no gana red ni dependencias (feature off).
- Un batch inválido no se aplica parcialmente.
- El esquema Arrow es estable y declarado antes del stream.
- Un fallo de TLS/auth no filtra filas ni detalles internos.

## Fases

1. Servidor Flight mínimo (GetSchema/DoGet) + cliente loopback.
2. DoPut con límites y transacción por batch.
3. Subset Flight SQL prepared + interoperabilidad pyarrow.
4. Auth/TLS por adapter y métricas.

## Riesgos

- Superficie de red y seguridad; opt-in y fail-closed.
- Compatibilidad de versiones Arrow Flight/tonic.
- No mezclar con pgwire ni MCP; cada adapter tiene su feature.

## Plan de pruebas

| Nivel | Prueba | Gate |
|---|---|---|
| Unitario | schema, batches, tickets, handles | `cargo test -p ruscadb --features arrow-flight` |
| Aceptación | AC-0219-01..04 | `cargo xtask trace` |
| Interop | pyarrow/DataFusion en loopback | job de interoperabilidad |
| Seguridad | TLS ausente, ticket inválido, batch enorme | fail-closed |
| Carga | stream de N batches con memoria acotada | O(batch) |

## Observabilidad y compatibilidad

- Métricas: `flight_connections`, `flight_do_get_batches`, `flight_do_put_rows`,
  `flight_errors{code}`, `flight_active_prepared`.
- Feature off: el binario base no enlaza tonic/prost ni abre sockets.
- ABI C y formato persistido intactos; Flight es una capa de transporte.

## Estado y desbloqueo

- **Estado**: `proposed/stub`; solo existe Arrow IPC stream/file.
- **Bloqueo**: servidor/cliente Flight, TLS/auth y dependencia tonic.
- **Para pasar a `accepted`**: DoGet/DoPut en loopback + fail-closed TLS.
