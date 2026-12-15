---
id: SPEC-0250
feature: supply_chain_security
status: proposed
maturity: placeholder
owner: security-team
appetite_days: 12
boundaries:
  crates: [xtask]
  files:
    - .github/workflows/release.yml
    - scripts/check_release_assets.py
    - docs/security/
    - .github/workflows/scorecard.yml
  out_of_scope: [sustituir auditores humanos, pentest de terceros]
fr:
  - { id: FR-0250-01, desc: "firma de artefactos con sigstore/cosign y provenance SLSA en el release" }
  - { id: FR-0250-02, desc: "OpenSSF Scorecard, dependabot/renovate y analisis estatico continuo (cargo-deny, audit, clippy)" }
  - { id: FR-0250-03, desc: "OSS-Fuzz o harness equivalente con corpus y cobertura de parser/WAL/HTTP" }
  - { id: FR-0250-04, desc: "paquete de auditoria externa: alcance, evidencia reproducible y checklist de sign-off para crypto/PQC" }
nf:
  - { id: NF-0250-01, desc: "sin secretos en repo; workflow con permisos minimos y pinning por SHA de actions" }
  - { id: NF-0250-02, desc: "verificacion de firma reproducible offline con cosign verify-blob y clave publica versionada" }
acceptance_criteria:
  - id: AC-0250-01
    given: un tag de release
    when: termina el workflow
    then: cada asset tiene firma verificable y attestation de provenance
    test: test_ac_0250_01_signed_release_and_provenance
  - id: AC-0250-02
    given: el repositorio
    when: corre Scorecard y dependabot en CI
    then: los resultados se publican y umbrales minimos quedan documentados
    test: test_ac_0250_02_scorecard_and_deps
  - id: AC-0250-03
    given: el paquete de auditoria PQC/crypto
    when: un auditor externo lo ejecuta
    then: reproduce KAT y hallazgos con hash de commit y entorno
    test: test_ac_0250_03_external_audit_package
exit_criteria:
  - cosign verify-blob en CI
  - python scripts/check_release_assets.py --dry-run
  - cargo xtask trace / contract / audit
---

# SPEC-0250 — Cadena de suministro y evidencia de seguridad externa

## Contexto

`SPEC-0221` (pqc_audit) dejó un harness reproducible pero el sign-off externo
sigue pendiente; `SPEC-0208` excluye explícitamente Sigstore; no hay SLSA,
Scorecard ni OSS-Fuzz. El audit M20 pide seguridad externa verificable.

## Propuesta

- Firma con cosign (keyless/OIDC en CI) y attestation de provenance SLSA level
  alcanzable; script de verificación offline con clave pública versionada.
- Scorecard con umbrales mínimos y pinning de actions por SHA.
- Integración OSS-Fuzz (o cron de fuzzing propio con corpus) sobre parser RQL,
  recovery WAL y adapters HTTP.
- Paquete de auditoría externa (alcance, evidencia, hashes) para crypto y
  ML-KEM; el sign-off es un hito operativo documentado.

## Riesgos

- Firma keyless requiere OIDC en GitHub Actions; fallback con clave estática
  gestionada fuera del repo.
- Falsos positivos de Scorecard: configurar y documentar exenciones.
