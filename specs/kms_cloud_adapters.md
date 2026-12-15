---
id: SPEC-0251
feature: kms_cloud_adapters
status: proposed
maturity: placeholder
owner: security-team
appetite_days: 12
boundaries:
  crates: [ruscadb-crypto, ruscadb]
  files:
    - crates/ruscadb/src/kms.rs
    - crates/ruscadb-crypto/src/
    - crates/ruscadb/tests/kms_cloud.rs
  out_of_scope: [HSM fisico, multi-tenant KMS, rotacion automatica de claves en runtime]
fr:
  - { id: FR-0251-01, desc: "adapters reales AWS KMS y GCP KMS detras del trait KeyProvider, con feature opt-in y endpoints inyectables" }
  - { id: FR-0251-02, desc: "cache local cifrada de claves envueltas con TTL y zeroizacion; fail-closed si el KMS no responde" }
  - { id: FR-0251-03, desc: "sin credenciales en codigo/logs; soporte de variables de entorno/roles y timeouts acotados" }
nf:
  - { id: NF-0251-01, desc: "0 dependencias de red en build por defecto; errores tipados sin filtrar secretos" }
  - { id: NF-0251-02, desc: "latencia de desenvuelto acotada por cache; reintentos con jitter y circuit breaker" }
acceptance_criteria:
  - id: AC-0251-01
    given: un KMS mock HTTP local con TLS de pruebas
    when: se desenvuelve una clave con el adapter AWS/GCP
    then: devuelve la clave correcta y los logs no contienen material sensible
    test: test_ac_0251_01_cloud_kms_roundtrip_masked
  - id: AC-0251-02
    given: un KMS caido o respuesta invalida
    when: se abre una base que requiere clave
    then: falla cerrado con error tipado y no cae a clave por defecto
    test: test_ac_0251_02_kms_unavailable_fail_closed
  - id: AC-0251-03
    given: dos aperturas seguidas con la misma clave envuelta
    when: se usa la cache
    then: la segunda no llama al KMS y el TTL expira correctamente
    test: test_ac_0251_03_kms_cache_ttl
exit_criteria:
  - cargo test -p ruscadb --all-features --test kms_cloud
  - cargo xtask trace / contract / audit
---

# SPEC-0251 — Adapters reales de KMS cloud (AWS/GCP)

## Contexto

`SPEC-0143` (kms_hsm_external) define el trait `KeyProvider`, un provider
local y `MissingKeyProvider` fail-closed; deja explícitamente fuera la
implementación real de AWS KMS/GCP KMS (`SPEC-0220` lo confirma). El audit
M20 pide completar los adapters cloud.

## Propuesta

- Adapters `AwsKmsProvider` (SigV4, API Encrypt/Decrypt) y `GcpKmsProvider`
  (OAuth2 via metadata/ADC, API projects.locations.keyRings.cryptoKeys) tras
  features `kms-aws`/`kms-gcp`.
- Endpoint configurable para pruebas con mock local TLS; timeouts,
  reintentos acotados y circuit breaker.
- Cache de claves envueltas con TTL y zeroización al expirar; nunca loggear
  ciphertext ni plaintext.
- Fail-closed: si el KMS falla o la respuesta no valida, error tipado.

## Complejidad

- Desenvuelto O(1) por clave; cache O(claves cargadas).

## Riesgos

- Credenciales: solo env/roles, jamás en repo; tests con mocks y
  `#[ignore]` para integración real opcional.

## Fuera de alcance

HSM físico, rotación automática en runtime y KMS multi-tenant.
