---
id: SPEC-0220
feature: external_adapters
status: implemented
maturity: real
owner: platform-team
appetite_days: 20
boundaries:
  crates: [ruscadb, ruscadb-mcp, ruscadb-crypto]
  files:
    - crates/ruscadb/src/pgwire.rs
    - crates/ruscadb/src/observability.rs
    - crates/ruscadb/src/backup.rs
    - crates/ruscadb/src/kms.rs
    - crates/ruscadb/src/onnx.rs
    - crates/ruscadb/Cargo.toml
  out_of_scope:
    - implementar servicios cloud reales dentro del core
    - credenciales o endpoints en el repositorio
    - sustituir los codecs existentes
    - garantizar latencia/SLA de red
fr:
  - { id: FR-0220-01, desc: "pgwire-tcp: servidor TCP opt-in sobre el codec v3, startup/query/terminate y errores tipados" }
  - { id: FR-0220-02, desc: "kms-external: trait KeyProvider, KmsProvider local y MissingKeyProvider fail-closed; AWS/GCP se inyectan" }
  - { id: FR-0220-03, desc: "otel-http: exporter OTLP/HTTP sobre el payload de spans existente" }
  - { id: FR-0220-04, desc: "s3-backend: puerto ObjectStore inyectable (S3/minio/local) y S3Backup con integridad" }
  - { id: FR-0220-05, desc: "onnx-runtime: ejecución ONNX opcional con fallback MLP puro" }
nf:
  - { id: NF-0220-01, desc: "todo adapter es feature/dep opcional; cero red por defecto" }
  - { id: NF-0220-02, desc: "secretos solo por env/inyección; logs enmascarados; errores sin credenciales" }
  - { id: NF-0220-03, desc: "timeouts, reintentos acotados y circuit breaker por adapter" }
  - { id: NF-0220-04, desc: "sin `unsafe` nuevo; TLS/auth y credenciales delegados a adapters auditables/fail-closed" }
acceptance_criteria:
  - id: AC-0220-01
    given: un servidor pgwire en loopback
    when: un cliente hace startup/query/terminate
    then: responde el wire v3 y errores tipados sin caerse
    test: test_ac_0220_01_pgwire_loopback
  - id: AC-0220-02
    given: un KMS/HSM de test inyectado
    when: se cifra/descifra una clave
    then: roundtrip correcto y fallo cerrado sin KMS/credenciales
    test: test_ac_0220_02_kms_fail_closed
  - id: AC-0220-03
    given: un exporter OTLP/HTTP de test
    when: se exportan spans
    then: recibe resourceSpans/scopeSpans con atributos esperados
    test: test_ac_0220_03_otlp_http
  - id: AC-0220-04
    given: un ObjectStore S3/local inyectado
    when: se hace backup/restore
    then: roundtrip e integridad verificados sobre el ObjectStore inyectado
    test: test_ac_0220_04_object_store_backup
  - id: AC-0220-05
    given: un modelo ONNX pequeño y la feature activa
    when: se infiere
    then: softmax v?lido y error tipado ante dimensi?n incorrecta
    test: test_ac_0220_05_onnx_optional
exit_criteria:
  - cargo test -p ruscadb --features pgwire-tcp,otel-http,s3-backend,onnx-runtime
  - cargo test -p ruscadb-mcp
  - cargo xtask trace / contract / audit verdes
  - prueba de fallo cerrado sin credenciales para cada adapter
rollback:
  - desactivar las features/adapters; el core embebido sigue sin red
sandbox:
  - cargo test -p ruscadb --features pgwire-tcp,otel-http,s3-backend,onnx-runtime
---
# SPEC-0220 — Adapters externos (pgwire, KMS/HSM, OTLP, S3, ONNX)

## Contexto

El core es embebido y sin red. Existen codecs o puertos parciales (pgwire v3,
payload OTLP, backup a object store, KMS local, ONNX), pero falta el
transporte/servicio real. Esta spec agrupa los adapters para no forzar
dependencias pesadas en el core y mantener `fail-closed` por defecto.

Fuentes: PostgreSQL wire protocol (codec existente), Flight SQL/PGlite como
referencia de exposición de un motor embebido, y prácticas de seguridad de
adapters. Ver `docs/research/frontier-2026-12-02-heavy-gaps.md` (H7).

## Superficie

Cada adapter es una feature independiente y off por defecto:

```text
pgwire-tcp   = ["pgwire", "tokio-net"]     # servidor TCP
kms-external = ["ruscadb-crypto"]          # KeyProvider inyectable
otel-http    = ["otel", "reqwest"]         # exporter OTLP/HTTP
s3-backend   = ["object_store"]            # backup/restore
onnx-runtime = ["ort"]                     # inferencia ONNX
```

Fuera de alcance: servicios cloud reales en el core, credenciales en repo y
SLA de red.

## Notas de diseño

### pgwire-tcp

- `TcpListener` + codec v3 existente; `startup`, `simple_query`, `terminate`.
- Auth opcional (trust/password/token) por adapter; timeout de conexión.
- Límite de conexiones y de tamaño de mensaje; errores `ErrorResponse` sanos.
- No se enlaza a `0.0.0.0` por defecto.

### KMS/HSM externo

```rust
pub trait KeyProvider {
    fn encrypt(&self, key_id: &str, plaintext: &[u8]) -> Result<Vec<u8>, RuscaError>;
    fn decrypt(&self, key_id: &str, ciphertext: &[u8]) -> Result<Vec<u8>, RuscaError>;
    fn wrap(&self, key_id: &str, key: &[u8]) -> Result<Vec<u8>, RuscaError>;
}
```

- Adapters AWS/GCP/local; sin credenciales, error `fail_closed`.
- El keystore local sigue siendo el default; el externo es opt-in.
- Secretos solo por env/inyección; nunca en logs.

### OTLP/HTTP

- Serializa `resourceSpans`/`scopeSpans` con el payload existente.
- Timeout y reintentos acotados; si el collector falla, no bloquea la query.
- Sin endpoint configurado, no-op (no error).

### S3/ObjectStore

- Backup/restore usa `ObjectStore` inyectable (S3/minio/local).
- Verifica hash/tamaño tras subir/descargar; no deja objetos parciales.
- `fail-closed` si falta credencial o bucket.

### ONNX

- `ort` opcional; fallback MLP puro si la feature está off.
- Modelo validado (inputs/outputs) antes de ejecutar; error tipado si no carga.
- Sin runtime, el comportamiento actual no cambia.

## Complejidad

```text
pgwire:  O(conexiones) + O(query)
KMS:     O(clave) + I/O de red
OTLP:    O(spans) por batch
S3:      O(bytes) de backup
ONNX:    O(modelo) fuera del core
```

## Invariantes

- Feature off ⇒ cero red, cero credenciales, cero dependencias nuevas.
- Todo adapter falla cerrado ante configuración incompleta.
- Los logs nunca incluyen secretos ni payloads sensibles.
- Un fallo de adapter no corrompe la base local.

## Fases

1. Traits/puertos + adapters locales de test (sin red real).
2. pgwire TCP + OTLP HTTP con tests de loopback.
3. KMS externo + S3 con credenciales inyectadas y fail-closed.
4. ONNX opcional + benchmarks.

## Riesgos

- Superficie de seguridad/red; todas opt-in y auditadas.
- Versiones de SDKs externos y compatibilidad.
- Coste de mantener cinco adapters; se prioriza por demanda medida.

## Plan de pruebas

| Nivel | Prueba | Gate |
|---|---|---|
| Unitario | traits/puertos, serialización, timeouts | `cargo test` por feature |
| Aceptación | AC-0220-01..05 | `cargo xtask trace` |
| Integración | loopback pgwire/OTLP, S3 local/minio | CI con servicios locales |
| Seguridad | sin credenciales/TLS, logs enmascarados | fail-closed |
| Compatibilidad | core sin features compila y no abre red | `cargo tree`/símbolos |

## Observabilidad y compatibilidad

- Métricas por adapter: conexiones, latencia, errores, reintentos, bytes.
- Logs con `redact` de tokens/claves; nunca payloads completos.
- Cada adapter es una feature aditiva; sin ella el core no gana red ni deps.
- No se cambia el formato de backup ni la ABI; los adapters implementan puertos.

## Estado y desbloqueo

- **Estado**: `proposed/stub`; existen codecs/puertos parciales, no servicios.
- **Bloqueo**: credenciales/entornos reales y decisión de dependencias.
- **Para pasar a `accepted`**: pgwire TCP + OTLP HTTP en loopback y KMS
  fail-closed con un provider de test.
