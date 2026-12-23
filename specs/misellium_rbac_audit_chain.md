---
id: SPEC-0258
feature: rbac_audit_chain
status: implemented
maturity: real
owner: security-team
appetite_days: 5
boundaries:
  crates: [ruscadb, ruscadb-mcp]
  files:
    - crates/ruscadb/src/auth.rs
    - crates/ruscadb/src/kms.rs
    - crates/ruscadb-mcp/src/lib.rs
  out_of_scope:
    - KMS remoto
    - OAuth
    - cifrado nuevo del store
    - roles fuera de Read/Write/Admin
fr:
  - { id: FR-0258-01, desc: "cada cuenta/instancia puede fijar su rol y el audit persistido es tamper-evident con hash chain" }
nf:
  - { id: NF-0258-01, desc: "default Admin sin regresion; el audit deshabilitado no escribe; sin dependencias criptograficas nuevas" }
acceptance_criteria:
  - id: AC-0258-01
    given: un fichero de audit con entradas encadenadas
    when: se altera, borra o reordena una entrada
    then: "la verificacion detecta la manipulacion e informa la primera entrada invalida"
    test: test_ac_0258_01_audit_chain_detects_tampering
  - id: AC-0258-02
    given: una base con rol Read/Write/Admin y audit habilitado
    when: se intenta una operacion no permitida
    then: "el RBAC la deniega, se registra el intento y los permisos por rol se respetan"
    test: test_ac_0258_02_rbac_denials_audited
  - id: AC-0258-03
    given: una cuenta nueva o instancia con rol propio
    when: se ejecutan operaciones en dos instancias
    then: "cada instancia conserva su rol y su audit sin mezclar entradas"
    test: test_ac_0258_03_instances_isolated
exit_criteria:
  - cargo test -p ruscadb --lib auth
  - cargo test -p ruscadb-mcp --test mcp_write_guard
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0258 — RBAC por cuenta e integridad del audit trail

## Outcome medible

El RBAC de RuscaDB deja de limitarse a un rol de instancia sin trazabilidad
integra y publica un contrato de permisos por rol/cuenta y de verificacion del
audit con cadena de hashes.

## Contexto (peticion de Misellium-Edge-AI)

Misellium-Edge-AI (`docs/specs/rusca-security-rbac.md`, 0054) pide roles
admin/operator/viewer por cuenta, permisos read/write/admin y audit trail
tamper-evident. RuscaDB ya expone `Role::{Read,Write,Admin}` y un audit JSONL
con CRC por linea (`crates/ruscadb/src/auth.rs`), pero no una cadena de hashes
encadenada ni un contrato por cuenta/multi-tenant.

## Propuesta

- Mantener `Role` y `set_role` actuales; anadir contexto de cuenta/instancia sin romper el default `Admin` ni renombrar variantes existentes.
- Encadenar cada linea de audit con `prev_hash` y `hash = H(prev_hash || payload)` usando el hash criptografico ya disponible en el workspace; documentar genesis y rotacion.
- Anadir `verify_audit_chain(path) -> Result<AuditVerification, RuscaError>` que detecte alteracion, eliminacion o reordenacion.
- Aplicar las comprobaciones RBAC en la fachada y en MCP; registrar denegaciones si el audit esta activo.

## Riesgos y mitigacion

- Cambiar el formato del audit puede romper consumidores que leen JSONL; usar campo `prev_hash` aditivo y version de cadena documentada, con modo legacy legible.
- El hash encadenado no protege contra borrado del fichero completo; documentar limite y combinar con backup/verificacion.

## Rollback

Revertir `verify_audit_chain` y el campo de cadena; el audit JSONL anterior sigue siendo legible.
