---
id: SPEC-0263
feature: xtask_guardian_followups
status: implemented
maturity: real
owner: architecture-team
appetite_days: 2
boundaries:
  crates: [xtask]
  files:
    - crates/xtask/src/complexity.rs
    - crates/xtask/src/duplication.rs
    - crates/xtask/src/main.rs
    - crates/xtask/tests/guardians.rs
    - api-baseline.json
    - duplication-baseline.txt
    - complexity-baseline.txt
    - .github/workflows/ci.yml
    - .github/workflows/release.yml
    - AGENTS.md
    - docs/verification.md
    - docs/release-checklist.md
  out_of_scope:
    - portar coverage_gate.py/branch_coverage_report.py a Rust (ya cableados en CI)
    - wrapper de cargo-deny/machete/udeps (ya hay cargo-deny en job security)
    - refactor completo de las funciones congeladas del baseline
fr:
  - { id: FR-0263-01, desc: "check-complexity no cuenta `||` de closures vacias como OR logico; el OR logico si cuenta y el baseline se regenera a la baja" }
  - { id: FR-0263-02, desc: "check-duplication [--update] detecta bloques de >=12 lineas normalizadas repetidos, congela por par de ficheros en duplication-baseline.txt y solo baja" }
  - { id: FR-0263-03, desc: "api-baseline.json versiona la API publica y `cargo xtask api-manifest --check api-baseline.json` corre en T1, release y docs" }
nf:
  - { id: NF-0263-01, desc: "0 dependencias nuevas; escaneo O(L*W) con W=12 constante; salida determinista y sin falsos positivos por tests/comments/strings" }
  - { id: NF-0263-02, desc: "no se duplica logica de coverage/deps ya cubierta por scripts/CI; solo se documenta la decision" }
acceptance_criteria:
  - id: AC-0263-01
    given: una funcion con `||` de OR logico, `||` de closure vacia (`(|| ...)`, `move ||`, `=> ||`) y strings/comentarios
    when: se escanea con el medidor de complejidad
    then: solo los OR logicos suman 1 cada uno; las closures vacias no suman
    test: test_ac_0263_01_complexity_ignores_closure_or
  - id: AC-0263-02
    given: dos ficheros con un bloque identico de 12 lineas normalizadas
    when: se ejecuta check-duplication sin baseline, con --update, tras crecer y tras reducirse
    then: falla como duplicado nuevo, congela 12 lineas, falla al crecer (update no sube) y poda al desaparecer; cfg(test) se ignora
    test: test_ac_0263_02_duplication_ratchet
  - id: AC-0263-03
    given: api-baseline.json y el workspace RuscaDB
    when: se ejecuta `cargo xtask api-manifest --check api-baseline.json` y se revisa CI/release/docs
    then: el comando pasa y ci.yml, release.yml, AGENTS.md, verification.md y release-checklist.md lo invocan/documentan
    test: test_ac_0263_03_api_manifest_baseline_gate
exit_criteria:
  - cargo test -p xtask
  - cargo xtask check-complexity
  - cargo xtask check-duplication
  - cargo xtask api-manifest --check api-baseline.json
  - cargo clippy --workspace --all-targets --all-features -- -D warnings
  - cargo xtask check-architecture / check-size / check-unsafe
  - cargo xtask check-specs / trace / contract / audit / check-changelog
  - python scripts/check_ci_config.py / check_docs.py
rollback:
  - Revertir el heuristico de closure en complexity.rs y regenerar complexity-baseline.txt.
  - Borrar duplication.rs, su baseline y el subcomando check-duplication.
  - Quitar api-baseline.json y los pasos api-manifest --check de CI/release/docs.
sandbox:
  - Fixtures temporales en tests unitarios de duplication.rs y complexity.rs (tempdir); api-baseline se valida contra el workspace real con el binario xtask.
---

# SPEC-0263 - Seguimiento del guardian xtask

## Contexto

Cierre de las brechas viables del research
`docs/research/frontier-2026-12-23-xtask-quality-ratchets.md`:

1. El escaner de complejidad contaba `||` de closures vacias como OR logico
   (falso positivo documentado en la spec anterior). Se distingue por contexto
   (`(`, `,`, `{`, `[`, `;`, `:`, `=>`, asignacion, `move`/`async`/`return`/`yield`).
2. Se anade `check-duplication` con baseline por par de ficheros (ventana de
   12 lineas normalizadas), solo-baja y sin ruido de `cfg(test)`/strings/comments.
3. `api-manifest --check` existia sin baseline y sin cableado T1; se versiona
   `api-baseline.json` (45 KB) y se ejecuta en el job `architecture`, en el gate
   de release y en la documentacion T1.

## Decisiones de alcance

- **Coverage/branch**: `scripts/coverage_gate.py` y
  `scripts/branch_coverage_report.py` ya estan cableados y bloqueando en el job
  `coverage` de `ci.yml` (y probados en `crates/xtask/tests/coverage_gate.rs` y
  `branch_coverage.rs`). Portarlos a Rust duplicaria 400+ lineas sin nueva
  senal; se mantienen como estan.
- **Dependencias**: `cargo-deny` (advisories/licenses/bans/sources) ya corre en
  el job `security` y `cargo-audit` en rustsec; un wrapper en xtask no anade
  senal y anadiria dependencia de herramienta externa. `cargo-machete`/`udeps`
  quedan fuera por requerir herramienta/nightly.
- **Mutation testing**: se ejecuta `cargo mutants` acotado a `xtask`; evidencia
  en `docs/verification.md`.
