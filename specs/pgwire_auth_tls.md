---
id: SPEC-0224
feature: pgwire_auth_tls
status: implemented
maturity: real
owner: platform-team
appetite_days: 5
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/pgwire_tcp.rs
    - crates/ruscadb/src/pgwire.rs
    - crates/ruscadb/src/observability.rs
    - crates/ruscadb/tests/adapters.rs
  out_of_scope:
    - SASL/SCRAM, OIDC y certificados de cliente
    - rotación de credenciales en caliente
    - pgwire extendido (prepared/binary)
fr:
  - { id: FR-0224-01, desc: "autenticación password cleartext estándar pgwire sobre Startup + PasswordMessage" }
  - { id: FR-0224-02, desc: "TLS opt-in con rustls; sin TLS configurado el modo es loopback/plaintext explícito" }
  - { id: FR-0224-03, desc: "password/usuario incorrectos fallan cerrado y no ejecutan queries" }
nf:
  - { id: NF-0224-01, desc: "TLS material se lee de PEM; errores sin filtrar clave" }
  - { id: NF-0224-02, desc: "sin unsafe ni dependencias nuevas obligatorias; feature `pgwire-tls` opt-in" }
acceptance_criteria:
  - id: AC-0224-01
    given: un servidor pgwire con usuario/password
    when: un cliente hace startup/password/query
    then: la credencial correcta consulta y la incorrecta no ejecuta queries
    test: test_ac_0224_01_pgwire_auth
  - id: AC-0224-02
    given: un servidor pgwire con TLS y el certificado de test
    when: un cliente rustls hace handshake y query
    then: recibe la fila sobre TLS
    test: test_ac_0224_02_pgwire_tls
exit_criteria:
  - cargo test -p ruscadb --test adapters --features pgwire-tcp,pgwire-tls
  - cargo xtask trace / contract / audit verdes
rollback:
  - desactivar `pgwire-tls` y `with_auth`; vuelve el servidor loopback sin auth
sandbox:
  - cargo test -p ruscadb --test adapters --features pgwire-tcp,pgwire-tls
---
# SPEC-0224 — pgwire auth/TLS

## Contexto

SPEC-0220 añadió el servidor pgwire TCP loopback, pero sin autenticación ni
TLS. Esta spec cierra esa superficie con password cleartext estándar y TLS
opt-in, sin meter dependencias nuevas en el build base.

## Diseño

- `PgWireAuth { user, password }`; el servidor lee `Startup`, exige
  `PasswordMessage` (`p`) y solo entonces envía `AuthenticationOk`.
- `FrontendMessage::Password` y `BackendMessage::AuthenticationCleartextPassword`
  completan el codec v3.
- `pgwire-tls` reutiliza `TlsConfig`/`build_tls_config` de observabilidad
  (rustls, PEM); `StreamOwned` envuelve el socket.
- Sin TLS, el servidor es loopback/plaintext explícito; no hay fallback
  silencioso desde TLS a claro.

## Seguridad

- Password solo por el canal (idealmente TLS); no se loguea.
- Errores de auth no revelan si el usuario existe.
- PEM inválido falla cerrado al construir el servidor.
- Sin `unsafe`.

## Evidencia

`crates/ruscadb/tests/adapters.rs`: auth correcta/incorrecta y handshake TLS
con el certificado de test.
