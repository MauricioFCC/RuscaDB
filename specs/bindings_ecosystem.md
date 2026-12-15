---
id: SPEC-0247
feature: bindings_ecosystem
status: proposed
maturity: placeholder
owner: bindings-team
appetite_days: 18
boundaries:
  crates: [ruscadb-ffi, ruscadb-py, ruscadb-node, ruscadb-wasm]
  files:
    - bindings/
    - crates/ruscadb-ffi/src/
    - crates/ruscadb-py/
    - crates/ruscadb-node/
  out_of_scope: [drivers asincronos complejos, ORM, migracion de datos]
fr:
  - { id: FR-0247-01, desc: "bindings Go, Java y .NET sobre el C-ABI existente con conformance compartida (hash canonico)" }
  - { id: FR-0247-02, desc: "Python DB-API 2.0 (PEP 249) y wheels manylinux/macos/windows" }
  - { id: FR-0247-03, desc: "prebuilds de Node por plataforma y smoke de instalacion en CI" }
  - { id: FR-0247-04, desc: "matriz de paridad documentada: prepared statements, transacciones, errores tipados y sync/async" }
nf:
  - { id: NF-0247-01, desc: "misma fixture de conformance en todos los lenguajes; sin duplicar logica de negocio en bindings" }
  - { id: NF-0247-02, desc: "ABI aditivo y documentado; versionado semver de bindings alineado al core" }
acceptance_criteria:
  - id: AC-0247-01
    given: la fixture de conformance comun
    when: se ejecuta en Go, Java y .NET via C-ABI
    then: el hash canonico coincide con el de Rust
    test: test_ac_0247_01_go_java_dotnet_conformance
  - id: AC-0247-02
    given: un proyecto Python limpio con wheel instalada
    when: se abre una base y se ejecutan operaciones DB-API 2.0
    then: el happy-path pasa y los errores exponen codigo estable
    test: test_ac_0247_02_python_dbapi_wheel_smoke
  - id: AC-0247-03
    given: un proyecto Node limpio
    when: se instala el prebuild de la plataforma
    then: el smoke preparado/transaccional pasa sin compilar Rust
    test: test_ac_0247_03_node_prebuild_smoke
exit_criteria:
  - conformance matrix en CI
  - cargo test -p ruscadb-ffi
  - cargo xtask trace / contract / audit
---

# SPEC-0247 — Ecosistema de bindings (Go/Java/.NET, Python DB-API, prebuilds)

## Contexto

Existen C-ABI, Python, Node, WASM y MCP con conformance compartida
(SPEC-0196/0211/0215). El audit M18 señala la brecha frente a motores con
muchos lenguajes: faltan Go/Java/.NET, Python DB-API con wheels y prebuilds
de Node; WASM prepared ya está cubierto por SPEC-0215.

## Propuesta

- Wrappers finos sobre el C-ABI (`ruscadb_ffi`) para Go (cgo), Java (JNA) y
  .NET (P/Invoke), sin lógica de negocio: solo mapping de tipos y errores.
- Python: implementar DB-API 2.0 sobre el wrapper actual y publicar wheels
  por plataforma en el pipeline de release (SPEC-0233).
- Node: `prebuildify`/N-API prebuilds por SO/arch y smoke sin toolchain.
- Una única suite de conformance generada desde fixtures del core.

## Complejidad

- Wrapper O(1) por llamada; los costes son de empaquetado y CI multi-SO.

## Riesgos

- Gestión de memoria y finalizers en lenguajes con GC: handles opacos +
  `free` explícito y tests de fuga.
- Matriz CI grande: cachear toolchains y ejecutar matrix por nightly si hace
  falta.

## Fuera de alcance

Drivers asíncronos avanzados, ORMs y herramientas de migración.
