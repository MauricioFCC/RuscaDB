---
id: SPEC-0227
feature: architecture_how
status: implemented
maturity: real
owner: architecture-team
appetite_days: 2
boundaries:
  crates: [xtask]
  files:
    - crates/xtask/src/how.rs
    - crates/xtask/src/graph.rs
    - crates/xtask/src/trace.rs
    - crates/xtask/src/main.rs
    - crates/xtask/src/guards.rs
    - crates/xtask/tests/how_cli.rs
    - specs/architecture_how.md
    - docs/research/frontier-2026-12-09-poteto-methods.md
    - docs/verification.md
    - docs/specs-index.md
    - CHANGELOG.md
    - AGENTS.md
  out_of_scope:
    - generar prosa arquitectonica con un LLM (el mapa es determinista; la explicacion narrativa sigue en docs/)
    - medir cobertura semantica de tests (solo se reportan recuentos)
    - reemplazar check-architecture (el gate valida; how solo explica)
fr:
  - { id: FR-0227-01, desc: "cargo xtask how imprime una seccion por crate declarada en architecture.toml con sus aristas y consumidores" }
  - { id: FR-0227-02, desc: "cargo xtask how <crate> detalla una sola crate con descripcion, specs, ficheros y gotchas" }
  - { id: FR-0227-03, desc: "la salida es determinista, de solo lectura y sin dependencias nuevas" }
  - { id: FR-0227-04, desc: "una crate no declarada produce un error accionable con codigo de salida 2" }
nf:
  - { id: NF-0227-01, desc: "complejidad O(F + L + E + S): una pasada por fichero, sin relecturas por crate" }
  - { id: NF-0227-02, desc: "sin unsafe; solo std, sin red ni estado global" }
  - { id: NF-0227-03, desc: "el mapa no puede desviarse del contrato: crates y aristas salen de architecture.toml" }
acceptance_criteria:
  - id: AC-0227-01
    given: un workspace con architecture.toml que declara crates y aristas
    when: se ejecuta how sin filtro
    then: imprime una seccion por crate declarada, con sus dependencias y consumidores en orden estable
    test: test_ac_0227_01_how_lists_declared_graph
  - id: AC-0227-02
    given: un workspace fixture con specs, size-baseline y unsafe-allowlist
    when: se ejecuta how sobre una crate concreta
    then: incluye su descripcion, las specs que la declaran en boundaries.crates y los gotchas de tamano/unsafe
    test: test_ac_0227_02_how_details_single_crate
  - id: AC-0227-03
    given: un nombre que no existe en architecture.toml
    when: se ejecuta how con ese nombre
    then: devuelve UnknownCrate con el nombre pedido y el CLI sale con codigo 2
    test: test_ac_0227_03_how_unknown_crate
  - id: AC-0227-04
    given: cualquier workspace
    when: se renderiza el mapa completo
    then: el conjunto de crates y de aristas impresas coincide exactamente con el declarado (cero invencion, cero omision)
    test: test_ac_0227_04_how_matches_declared_graph
---

# SPEC-0227 — `cargo xtask how`: mapa de arquitectura para agentes

## Contexto

RuscaDB tiene 24 crates y 222 specs. Un agente que llega a una tarea debe
descubrir a mano que crate posee un concepto, que specs lo gobiernan y que
ficheros estan congelados por tamano o `unsafe`. Los gates existentes
(`check-architecture`, `trace`, `contract`, `audit`) **validan** el contrato,
pero no lo **explican**.

La investigacion `docs/research/frontier-2026-12-09-poteto-methods.md` concluye
que el unico artefacto transferible con beneficio neto es el modo *explain* de
la skill `how` de poteto, reducido a su parte determinista: un mapa generado
desde el contrato declarado, no un documento que envejece.

## Decision

Anadir `cargo xtask how [crate]` como comando de orientacion (no gate). Lee
`architecture.toml` (fuente de verdad), `specs/*.md`, `size-baseline.txt` y
`unsafe-allowlist.toml`, y emite markdown con la estructura
Overview / Depende de / Consumido por / Specs / Donde vive / Gotchas.

## Invariantes

1. **Cero invencion**: toda crate y arista impresa proviene de
   `architecture.toml`; el mapa no infiere dependencias del codigo.
2. **Determinismo**: orden por nombre de crate, por ruta y por id de spec;
   sin timestamps ni rutas absolutas.
3. **Solo lectura**: no escribe ficheros ni toca la base de datos.
4. **Frontera unica**: los hechos se miden una vez (O(F) ficheros) y se
   reutilizan; no hay escaneos por crate.

## Complejidad

Antes: cada pregunta "¿donde vive X?" costaba un `grep`/lectura repetida sobre
el workspace (O(F) por consulta, con riesgo de staleness).

Despues: una pasada O(F + L + E + S) para el mapa completo o para una crate,
con salida O(C + E + S). Sin cambios asintoticos en el motor: la mejora es de
orientacion, no de ejecucion.

## No objetivos

- Prosa arquitectonica generada por modelo (queda en `docs/` revisada a mano).
- Cobertura semantica de tests: los recuentos son estructurales.
- Sustituir `check-architecture`, `trace`, `contract` o `audit`.
