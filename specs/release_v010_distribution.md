---
id: SPEC-0233
feature: release_v010_distribution
status: proposed
maturity: placeholder
owner: release-ops
appetite_days: 5
boundaries:
  crates: [ruscadb, ruscadb-cli, xtask]
  files:
    - .github/workflows/release.yml
    - scripts/check_release_assets.py
    - scripts/install.sh
    - scripts/install.ps1
    - crates/ruscadb/Cargo.toml
    - docs/release-checklist.md
  out_of_scope: [LTS formal post-1.0, firma Sigstore/SLSA (SPEC-0250), PyPI/npm]
fr:
  - { id: FR-0233-01, desc: "tag v0.1.0 + GitHub Release con 18 assets (8 targets), checksums SHA-256 y SBOM CycloneDX" }
  - { id: FR-0233-02, desc: "publicacion en crates.io en orden topologico del workspace con --locked y versiones sincronizadas" }
  - { id: FR-0233-03, desc: "instaladores install.sh/.ps1/.py apuntan a assets reales y hacen smoke post-install en ubuntu/windows/macos" }
  - { id: FR-0233-04, desc: "politica SemVer documentada (API estable vs experimental) y MSRV 1.89 verificado" }
nf:
  - { id: NF-0233-01, desc: "release reproducible: mismo tag produce mismos checksums; sin secretos en logs" }
  - { id: NF-0233-02, desc: "dry-run offline valida matrices sin red; el job real solo corre en tags v*" }
acceptance_criteria:
  - id: AC-0233-01
    given: tag v0.1.0 y workflow release.yml
    when: termina el job
    then: existen assets, checksums y SBOM para todos los targets y releases/latest responde
    test: test_ac_0233_01_release_assets_live
  - id: AC-0233-02
    given: crates publicados en crates.io
    when: se ejecuta cargo add ruscadb en un proyecto limpio
    then: compila y el happy-path de docs/MVP.md pasa
    test: test_ac_0233_02_crates_io_smoke
  - id: AC-0233-03
    given: un instalador por SO (Linux/macOS/Windows)
    when: se instala y ejecuta ruscadb --version
    then: la version coincide con el tag y el checksum fue verificado
    test: test_ac_0233_03_installer_smoke
  - id: AC-0233-04
    given: CHANGELOG [0.1.0] y notas de release
    when: corre check-changelog
    then: las notas coinciden con la seccion del CHANGELOG
    test: test_ac_0233_04_changelog_parity
exit_criteria:
  - cargo xtask check-changelog / check-release-checklist
  - scripts/check_release_assets.py --dry-run
  - smoke matrix ubuntu/windows/macos
---

# SPEC-0233 — Distribución pública v0.1.0 (crates.io + instaladores)

## Contexto

SPEC-0089/0208/0213 implementan el pipeline y el checklist en dry-run, pero
la publicación real sigue pendiente: no hay tag `v*`, `releases/latest`
devuelve 404 y el workspace no está en crates.io (`cargo add ruscadb` no
funciona). SPEC-0208 deja explícitamente fuera `publicar crates.io`, firma
Sigstore y mirrors.

## Propuesta

- Publicar `v0.1.0` con el checklist existente sin dry-run.
- Publicar crates en orden topológico (`ruscadb-core`, `ruscadb-storage`,
  `ruscadb-wal`, ..., `ruscadb`, `ruscadb-cli`), versiones sincronizadas y
  `--locked`.
- Verificar instaladores contra assets reales en los tres sistemas.
- Documentar SemVer y la lista de API estable tomada de `docs/MVP.md`.
- Firma de artefactos, provenance SLSA y Scorecard pasan a SPEC-0250.

## Complejidad

- Operación O(1): no cambia el motor; el coste es de proceso y verificación.

## Riesgos

- Tags inmutables: un asset erroneo requiere nueva version patch.
- Dependencias internas deben publicarse antes que la fachada.

## Fuera de alcance

LTS post-1.0, publicación PyPI/npm (SPEC-0247), firma y hardening de cadena de
suministro (SPEC-0250).
