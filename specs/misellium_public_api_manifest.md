---
id: SPEC-0257
feature: public_api_manifest
status: implemented
maturity: real
owner: platform-team
appetite_days: 4
boundaries:
  crates: [ruscadb, xtask]
  files:
    - crates/ruscadb/src/lib.rs
    - crates/xtask/src/main.rs
  out_of_scope:
    - cambiar la API publica existente
    - publicar codigo privado
    - dependencias externas
fr:
  - { id: FR-0257-01, desc: "cargo xtask api-manifest emite un manifiesto JSON determinista de la superficie publica de ruscadb y sus features" }
nf:
  - { id: NF-0257-01, desc: "sin dependencias nuevas; salida ordenada y reproducible byte a byte" }
acceptance_criteria:
  - id: AC-0257-01
    given: el crate expone simbolos publicos y features declaradas
    when: se ejecuta cargo xtask api-manifest --json dos veces
    then: "los dos JSON son identicos y contienen id, version, features y simbolos publicos con ruta canonica"
    test: test_ac_0257_01_manifest_deterministic
  - id: AC-0257-02
    given: un simbolo publico se marca deprecado o se retira en una rama
    when: se ejecuta el manifiesto
    then: "el manifiesto reporta el cambio de firma/deprecacion y el gate de compatibilidad lo detecta"
    test: test_ac_0257_02_manifest_detects_changes
exit_criteria:
  - cargo test -p xtask api_manifest
  - cargo xtask api-manifest --json
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0257 — Manifiesto de API publica para consumidores embebidos

## Outcome medible

Misellium mantiene adaptadores sobre RuscaDB y necesita clasificar cada
adaptador sin consumidor (`adopt`, `keep`, `delete`) con evidencia en lugar de
leer el codigo fuente del hermano. Un manifiesto versionado de la superficie
publica y sus features elimina la inspeccion manual y hace verificable la
compatibilidad ABI/API.

## Contexto (peticion de Misellium-Edge-AI)

Misellium-Edge-AI (`docs/specs/rusca-adapters-huerfanos.md`, 0028) mantiene
un ledger de adaptadores RuscaDB sin consumidor y decide su destino. RuscaDB
ya reexporta publicamente los adaptadores en `crates/ruscadb/src/lib.rs`, pero
no publica un inventario maquina-legible de simbolos, feature gates y estado
de deprecacion que el consumidor pueda comparar con su ledger.

## Propuesta

- Anadir un subcomando `api-manifest` a `cargo xtask` que recorra los `pub use`/`pub struct`/`pub fn`/`pub enum` de `lib.rs` y declare features leidas de `Cargo.toml`.
- Esquema JSON versionado con `schema_version`, `crate_version`, `features` y `symbols` ordenados por ruta canonica.
- Anotar deprecaciones existentes con `deprecated: true` y documentar que retirar un simbolo exige bump de version y actualizacion del manifiesto.
- Anadir test de determinismo y test que la lista de simbolos clave no desaparezca sin aviso.

## Riesgos y mitigacion

- El escaneo de Rust debe ignorar comentarios y bloques `#[cfg(test)]`; usar parser simple ya existente en xtask o listas canonicas, sin dependencias nuevas.
- El manifiesto no es un contrato de ABI de FFI; documentar que es superficie Rust publica.

## Rollback

Revertir el subcomando y el test; no cambia el formato persistido ni la API de `Database`.
