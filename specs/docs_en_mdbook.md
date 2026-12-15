---
id: SPEC-0248
feature: docs_en_mdbook
status: proposed
maturity: placeholder
owner: docs-team
appetite_days: 12
boundaries:
  crates: [xtask]
  files:
    - docs/en/
    - mkdocs.yml
    - docs/README.md
    - README.md
  out_of_scope: [traduccion automatica sin revision, blog corporativo]
fr:
  - { id: FR-0248-01, desc: "documentacion publica en ingles de inicio rapido, API, guia RQL, operacion y limites, enlazada desde README" }
  - { id: FR-0248-02, desc: "sitio estatico (mdBook o MkDocs) generado desde docs/ con navegacion y busqueda offline" }
  - { id: FR-0248-03, desc: "ejemplos por vertical: RAG documental, memoria de agentes, ticks financieros, IoT" }
  - { id: FR-0248-04, desc: "gate de docs extendido: enlaces, anclas y cobertura de paginas clave en ambos idiomas" }
nf:
  - { id: NF-0248-01, desc: "build del sitio reproducible y sin red; 0 enlaces rotos; no duplicar la fuente de verdad de estado" }
acceptance_criteria:
  - id: AC-0248-01
    given: el sitio de documentacion
    when: se ejecuta el build offline
    then: genera HTML sin errores y contiene las paginas clave enlazadas
    test: test_ac_0248_01_site_build_offline
  - id: AC-0248-02
    given: el gate de documentacion
    when: se ejecuta sobre docs/ y docs/en/
    then: 0 enlaces/anclas rotos en ambos idiomas
    test: test_ac_0248_02_bilingual_docs_gate
  - id: AC-0248-03
    given: los ejemplos por vertical
    when: se ejecutan en CI
    then: cada uno compila y produce la salida esperada
    test: test_ac_0248_03_vertical_examples_smoke
exit_criteria:
  - python scripts/check_docs.py
  - build offline del sitio
  - cargo xtask trace / contract / audit
---

# SPEC-0248 — Documentación pública en inglés y sitio estático

## Contexto

El backlog marca “mdBook/MkDocs” y “traducción EN” como diferidos; la
documentación es mayormente en español y no hay sitio publicado. El audit M19
lo considera bloqueo de adopción.

## Propuesta

- `docs/en/` con quickstart, API (`Database`, `DbConfig`, CLI), guía RQL,
  operación (backup, KMS, WAL), límites y roadmap resumido.
- Generador mdBook/MkDocs con `docs/en/` como fuente; publicación en GitHub
  Pages como job de release (sin red en tests).
- Ejemplos verticales ejecutables y cubiertos por smoke.
- Regla de fuente única: los conteos y estados enlazan a `specs-index` y
  `verification` en lugar de duplicarse.

## Riesgos

- Drift ES/EN: el gate de docs comprueba que las páginas clave existan en
  ambos idiomas y que los enlaces resuelvan.
