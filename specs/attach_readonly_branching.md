---
id: SPEC-0252
feature: attach_readonly_branching
status: proposed
maturity: placeholder
owner: facade-team
appetite_days: 14
boundaries:
  crates: [ruscadb, ruscadb-txn, ruscadb-query]
  files:
    - crates/ruscadb/src/branching.rs
    - crates/ruscadb/src/database.rs
    - crates/ruscadb/tests/attach_branching.rs
  out_of_scope: [distributed, merge remoto, replicacion (SPEC-0243)]
fr:
  - { id: FR-0252-01, desc: "ATTACH de base/source en solo lectura (fichero o branch) consultable via RQL sin copiar datos" }
  - { id: FR-0252-02, desc: "branching persistente con fork, merge y rebase sobre snapshots MVCC y resolucion de conflictos explicita" }
  - { id: FR-0252-03, desc: "DETACH y aislamiento: escrituras al branch no afectan main hasta merge" }
nf:
  - { id: NF-0252-01, desc: "ATTACH solo lectura falla con error tipado si se intenta escribir; O(1) al abrir" }
  - { id: NF-0252-02, desc: "merge/rebase deterministas y crash-safe con WAL; sin corrupcion del branch main" }
acceptance_criteria:
  - id: AC-0252-01
    given: una base adjunta con ATTACH en solo lectura
    when: se ejecuta SELECT sobre sus tablas
    then: devuelve filas correctas y cualquier DML falla con error tipado
    test: test_ac_0252_01_attach_readonly_query
  - id: AC-0252-02
    given: un branch forked con cambios en filas disjuntas
    when: se hace merge al main
    then: los cambios se integran y el main conserva su historia
    test: test_ac_0252_02_branch_fork_merge_disjoint
  - id: AC-0252-03
    given: dos branches que modifican la misma fila
    when: se intenta merge
    then: devuelve conflicto tipado con opciones y no muta main
    test: test_ac_0252_03_branch_merge_conflict
exit_criteria:
  - cargo test -p ruscadb --test attach_branching
  - crash test de merge a mitad
  - cargo xtask trace / contract / audit
---

# SPEC-0252 — ATTACH read-only y branching persistente (fork/merge/rebase)

## Contexto

El audit M21 destaca que el servidor pgwire TCP y auth/TLS ya están
implementados (SPEC-0220/0224) y que el branching (`CowBTree`/`Branch`) y
ATTACH read-only quedan como producto. `SPEC-0139` (cow_branching) solo
implementa `fork` por copia; merge/rebase y conflictos están fuera de alcance.

## Propuesta

- `ATTACH '<ruta>' AS nombre (READ ONLY)` con resolución de tablas en el
  catálogo de la conexión y pushdown de filtros/proyección al source.
- Branching persistente sobre MVCC: `fork(branch, snapshot)`, `merge`
  (disjunto y con detección de conflictos por fila/clave), `rebase`.
- Metadatos de branches versionados y recuperables tras crash; el main no
  se modifica hasta un merge válido.
- `DETACH` libera el source y sus snapshots asociados.

## Complejidad

- ATTACH: O(1) al abrir; consultas O(escaneo del source) con pushdown.
- Merge: O(cambios del branch); conflicto por intersección de write-sets.

## Riesgos

- Bloqueo de ficheros entre ATTACH read-only y writer del source: compartir
  el protocolo de lectores (SPEC-0232) cuando aplique.
- Conflictos semánticos (same-row updates): política explícita y errores
  accionables.
