---
id: SPEC-0262
feature: xtask_quality_ratchets
status: implemented
maturity: real
owner: architecture-team
appetite_days: 3
boundaries:
  crates: [xtask]
  files:
    - crates/xtask/src/source.rs
    - crates/xtask/src/complexity.rs
    - crates/xtask/src/hygiene.rs
    - crates/xtask/src/features.rs
    - crates/xtask/src/guards.rs
    - crates/xtask/src/main.rs
    - crates/xtask/tests/guardians.rs
    - architecture.toml
    - complexity-baseline.txt
    - Cargo.toml
    - crates/ruscadb-ffi/src/lib.rs
    - .github/workflows/ci.yml
    - .github/workflows/release.yml
  out_of_scope:
    - refactor de las 148 funciones congeladas en el baseline
    - AST completo de Rust via syn/rustc_parse en xtask
    - deteccion de duplicacion o dependencias no usadas
    - cambios de API publica
fr:
  - { id: FR-0262-01, desc: "`cargo xtask check-complexity [--update]` mide lineas y complejidad ciclomatica simple por funcion de produccion y congela las que superan `[complexity]` de architecture.toml en complexity-baseline.txt (solo baja)" }
  - { id: FR-0262-02, desc: "`cargo xtask check-hygiene` prohibe `.unwrap()`, `.expect(`, `panic!`, `todo!`, `unimplemented!` y `dbg!` en produccion y referencia archivo:linea" }
  - { id: FR-0262-03, desc: "`cargo xtask check-features` valida que FEATURES iguale las claves publicas de [features], sin duplicados, y que default e implicaciones referencien features declaradas" }
  - { id: FR-0262-04, desc: "`[workspace.lints]` endurece missing_docs, unwrap_used y expect_used a deny; CI T1 (job architecture) y release gate ejecutan los tres guards" }
nf:
  - { id: NF-0262-01, desc: "0 dependencias nuevas (std + serde_json); escaneo O(L + F) en una pasada y salida determinista" }
  - { id: NF-0262-02, desc: "el escaneo ignora strings, raw strings, comentarios (anidados), literales de caracter y modulos #[cfg(test)]; sin falsos positivos" }
  - { id: NF-0262-03, desc: "docstrings ES; sin unwrap/expect en produccion; errores accionables con ruta:linea" }
acceptance_criteria:
  - id: AC-0262-01
    given: una funcion de produccion con decisiones y otra dentro de #[cfg(test)]/cfg(all(test, ...)) con llaves y marcadores en strings/comentarios
    when: se escanean las fuentes con el medidor de complejidad
    then: solo la funcion de produccion se reporta con lineas y complejidad exactas; tests, strings y comentarios no cuentan
    test: test_ac_0262_01_complexity_scanner
  - id: AC-0262-02
    given: un baseline de complejidad con una funcion congelada
    when: la funcion crece o aparece una funcion nueva sobre el umbral y se ejecuta check-complexity (con y sin --update)
    then: falla citando ruta:linea y presupuesto; --update solo baja/poda y nunca auto-inscribe ni sube
    test: test_ac_0262_02_complexity_ratchet
  - id: AC-0262-03
    given: fuentes falsas con unwrap/expect/panic/todo/unimplemented/dbg en produccion y los mismos marcadores dentro de #[cfg(test)]
    when: se ejecuta check-hygiene
    then: falla solo por los hits de produccion con archivo:linea y pasa cuando produccion queda limpia
    test: test_ac_0262_03_hygiene_guard
  - id: AC-0262-04
    given: Cargo.toml de ruscadb y features.rs validos y luego con feature faltante, sobrante, duplicada o default/implicacion inexistente
    when: se ejecuta check-features
    then: pasa con el manifiesto coherente y falla con accion accionable en cada drift
    test: test_ac_0262_04_features_guard
  - id: AC-0262-05
    given: el workspace RuscaDB con CI y documentacion de gates
    when: se revisa la politica de lints y el cableado de los guards
    then: missing_docs/unwrap_used/expect_used son deny, ci.yml/release.yml ejecutan los comandos y AGENTS/verification/release-checklist los documentan
    test: test_ac_0262_05_policy_and_ci_wiring
exit_criteria:
  - cargo test -p xtask
  - cargo xtask check-complexity
  - cargo xtask check-hygiene
  - cargo xtask check-features
  - cargo clippy --workspace --all-targets --all-features -- -D warnings
  - cargo xtask check-architecture
  - cargo xtask check-size
  - cargo xtask check-unsafe
  - cargo xtask check-specs
  - cargo xtask trace
  - cargo xtask contract
  - cargo xtask audit
  - cargo xtask check-changelog
  - python scripts/check_ci_config.py
  - python scripts/check_docs.py
rollback:
  - Revertir los tres subcomandos y sus modulos; borrar complexity-baseline.txt.
  - Volver missing_docs/unwrap_used/expect_used a warn y quitar los pasos de CI/release.
sandbox:
  - Crear un crate temporal en tempdir con una funcion que supere max_lines/max_cyclomatic y ejecutar check-complexity --update, check y check-hygiene sobre los fixtures.
---

# SPEC-0262 - Ratchets de calidad en xtask: complejidad, higiene y features

## Contexto

La auditoria de `docs/research/frontier-2026-12-23-xtask-quality-ratchets.md`
confirma que `xtask` ya cubre arquitectura, tamano de fichero, `unsafe`,
trazabilidad SDD, commits, changelog, benchmark y mutacion, pero deja abiertas
cuatro brechas: FF-06 (complejidad por funcion), higiene de produccion
(`unwrap`/`expect`/`panic!`/`todo!`/`dbg!`), verificacion del manifiesto de
features sin compilar y lints de calidad en `warn` (G2 de la auditoria de
arquitectura).

## Superficie

- `crates/xtask/src/source.rs`: saneado de comentarios/strings/raw strings y
  mascara de items `#[cfg(test)]`; base comun de los escaneos.
- `crates/xtask/src/complexity.rs`: `check-complexity [--update]`, umbrales
  `[complexity]` de `architecture.toml` y `complexity-baseline.txt`.
- `crates/xtask/src/hygiene.rs`: `check-hygiene`.
- `crates/xtask/src/features.rs`: `check-features`.
- `crates/xtask/src/main.rs`: despacho de los tres comandos.
- `Cargo.toml`: `missing_docs`, `unwrap_used`, `expect_used` a `deny`.
- `crates/ruscadb-ffi/src/lib.rs`: elimina el unico `unwrap` de produccion.
- CI/release/docs: wiring en `ci.yml`, `release.yml`, `AGENTS.md`,
  `docs/verification.md`, `docs/release-checklist.md`.

## Notas de diseno

- **Complejidad simple documentada**: `C = 1 + if + while + for + loop + match
  + && + || + ?`; umbrales FF-06 `max_lines = 60`, `max_cyclomatic = 10`.
- **Ratchet honesto**: el baseline se genera una vez y solo baja; una funcion
  nueva sobre umbral no se auto-inscribe (mismo contrato que `check-size`).
- **Cero falsos positivos economicos**: el saneado convierte strings, raw
  strings, comentarios anidados y literales de caracter en espacios antes de
  contar llaves o tokens; los modulos de test se enmascaran linea a linea.
- **Sin dependencias nuevas**: `xtask` sigue con `std + serde_json`.

## Rollback

Revertir los modulos y comandos; borrar `complexity-baseline.txt`; restaurar
los lints a `warn`; quitar pasos de CI/release y documentacion asociada.
