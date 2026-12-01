---
id: SPEC-0213
feature: release_checklist
status: implemented
maturity: real
owner: release-ops
appetite_days: 2
boundaries:
  crates: [xtask]
  files:
    - docs/release-checklist.md
    - docs/release-benchmarks.md
    - scripts/check_release_checklist.py
    - crates/xtask/tests/release_checklist.rs
  out_of_scope: [crear/pushear el tag v*, publicar assets, firma Sigstore, reproduccion de benchmarks en CI]
fr:
  - { id: FR-0213-01, desc: "checklist de release con version, gates, ABI, bindings, benchmarks, assets y pasos operativos" }
  - { id: FR-0213-02, desc: "gate offline que valida version/changelog, checklist, workflow, instaladores, simbolos, wrappers y docs" }
  - { id: FR-0213-03, desc: "benchmarks de release publicados (recall@5/p50) y comandos de reproduccion" }
  - { id: FR-0213-04, desc: "SBOM CycloneDX generado desde Cargo.lock y adjunto al release" }
nf:
  - { id: NF-0213-01, desc: "gate O(ficheros) sin red ni compilacion; exit 0/1/2" }
  - { id: NF-0213-02, desc: "los pasos operativos (tag/push/publicacion) se declaran, no se simulan" }
acceptance_criteria:
  - id: AC-0213-01
    given: el repositorio listo para release
    when: se ejecuta scripts/check_release_checklist.py --dry-run
    then: valida version/changelog, checklist, workflow, ABI, bindings y docs y sale 0
    test: test_ac_0213_01_release_checklist_ok
  - id: AC-0213-02
    given: una raiz incompleta (sin checklist/workflow/docs)
    when: se ejecuta el validador con --root
    then: devuelve exit 1 y lista las incidencias sin tocar red
    test: test_ac_0213_02_release_checklist_detects_gaps
  - id: AC-0213-03
    given: metadata de Cargo con paquetes y licencias
    when: se ejecuta scripts/generate_sbom.py
    then: produce un CycloneDX 1.5 con componentes y version
    test: test_ac_0213_03_sbom_generator
exit_criteria:
  - cargo test -p xtask --test release_checklist
  - python scripts/check_release_checklist.py --dry-run
  - python scripts/check_release_assets.py --dry-run
  - cargo xtask trace
  - cargo xtask contract
  - cargo xtask audit
rollback:
  - eliminar el script y el documento; los gates de release existentes (assets/CI) siguen
sandbox:
  - python scripts/check_release_checklist.py --dry-run --json
---
# SPEC-0213 — Checklist de release

## Contexto

El release depende de gates repartidos (CI, assets, ABI, bindings, docs y
benchmarks). Faltaba un documento único y un gate offline que detecte
inconsistencias antes de crear el tag `v*`.

## Diseño

1. `docs/release-checklist.md`: versión/changelog, gates, C-ABI/bindings,
   benchmarks, empaquetado y post-release; los pasos con permisos (tag/push) se
   marcan como operativos.
2. `scripts/check_release_checklist.py --dry-run`: sin red ni compilación;
   valida versión, changelog, secciones, `release.yml` (8 targets, tar.gz,
   sha256, SBOM), instaladores/fallback, símbolos FFI, wrappers Python/Node,
   docs de búsqueda, MCP, blobs y benchmarks.
3. `docs/release-benchmarks.md`: recall@5/p50 de exact/binary/quantized/filtered
   y comando de reproducción.
4. `scripts/generate_sbom.py`: CycloneDX 1.5 desde `cargo metadata`; el
   workflow lo publica como `ruscadb-sbom-cyclonedx.json`.

## Complejidad

```text
gate: O(F) archivos leídos, O(1) memoria, sin red ni cargo
```

## TDD adversarial

- El validador sale 0 sobre el repo y 1 sobre una raíz vacía (fixture), sin
  tocar red.
- El documento contiene las 6 secciones y los ítems operativos declarados.

## Riesgos

El tag y la publicación requieren permisos humanos; el gate no los simula. Los
benchmarks son de hardware de referencia, no un gate determinista.
