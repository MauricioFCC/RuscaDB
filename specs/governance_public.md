---
id: SPEC-0249
feature: governance_public
status: proposed
maturity: placeholder
owner: product-team
appetite_days: 4
boundaries:
  crates: [xtask]
  files:
    - CONTRIBUTING.md
    - SECURITY.md
    - CODEOWNERS
    - docs/roadmap/LTS.md
  out_of_scope: [fundacion formal, comite de gestion externo]
fr:
  - { id: FR-0249-01, desc: "CONTRIBUTING.md publico con flujo de issues/PRs, gates T1/T2/T3, estilo de commits y DCO/CLA" }
  - { id: FR-0249-02, desc: "SECURITY.md con politica de divulgacion responsable, versiones soportadas y contacto" }
  - { id: FR-0249-03, desc: "politica de soporte/LTS y roadmap publico con hitos y compatibilidad SemVer" }
  - { id: FR-0249-04, desc: "CODEOWNERS y programa de early adopters con checklist de onboarding" }
nf:
  - { id: NF-0249-01, desc: "sin secretos ni contactos personales en el repo; enlaces verificados por check_docs" }
acceptance_criteria:
  - id: AC-0249-01
    given: el repositorio publico
    when: se revisan los archivos de gobernanza
    then: CONTRIBUTING, SECURITY, CODEOWNERS y roadmap LTS existen y enlazan a gates reales
    test: test_ac_0249_01_governance_files_present
  - id: AC-0249-02
    given: el gate de documentacion
    when: se ejecuta
    then: los enlaces de los documentos de gobernanza no estan rotos
    test: test_ac_0249_02_governance_links_valid
exit_criteria:
  - python scripts/check_docs.py
  - revision humana de la politica de seguridad
  - cargo xtask trace / contract / audit
---

# SPEC-0249 — Gobernanza pública y programa open source

## Contexto

El proyecto es público pero el audit M22 señala la ausencia de gobernanza
visible: CONTRIBUTING público, roadmap LTS, SECURITY policy y mitigación de
bus-factor. Es coste bajo y alto impacto para adopción.

## Propuesta

- Documentos canónicos en la raíz y `docs/roadmap/LTS.md` con ventanas de
  soporte y política SemVer (enlazando SPEC-0233).
- `CODEOWNERS` por crate/área (alineado con `architecture.toml`).
- Checklist de early adopters y canal de feedback.
- SECURITY.md con SLA de respuesta y alcance (cripto, PQC, adapters).

## Riesgos

- Prometer LTS antes de 1.0: la política se marca como borrador hasta
  `v1.0.0`.
