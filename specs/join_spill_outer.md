---
id: SPEC-0223
feature: join_spill_outer
status: implemented
maturity: real
owner: query-team
appetite_days: 3
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/join/spill.rs
    - crates/ruscadb/src/join.rs
    - crates/ruscadb/tests/join_spill_outer.rs
  out_of_scope:
    - sort-merge join
    - join de más de dos tablas
    - compresión de spill
fr:
  - { id: FR-0223-01, desc: "RIGHT JOIN puede ejecutarse con spill y conserva interiores sin match" }
  - { id: FR-0223-02, desc: "FULL JOIN puede ejecutarse con spill y conserva ambos lados sin match" }
  - { id: FR-0223-03, desc: "el seguimiento de interiores emparejados usa RecordId y no duplica filas" }
nf:
  - { id: NF-0223-01, desc: "misma semántica que el camino en memoria; sin filas perdidas/duplicadas" }
  - { id: NF-0223-02, desc: "memoria O(presión) salvo partición skew, que conserva un set de ids acotado al partición" }
acceptance_criteria:
  - id: AC-0223-01
    given: tablas con claves sin match y presupuesto pequeño
    when: se ejecuta RIGHT JOIN
    then: devuelve las mismas filas que el camino en memoria
    test: test_ac_0223_01_right_spill
  - id: AC-0223-02
    given: tablas con claves sin match y presupuesto pequeño
    when: se ejecuta FULL JOIN
    then: conserva filas de ambos lados sin duplicarlas
    test: test_ac_0223_02_full_spill
  - id: AC-0223-03
    given: un RIGHT JOIN con una partición skew
    when: se ejecuta con spill
    then: no se pierde ningún interior sin match
    test: test_ac_0223_03_right_skew
exit_criteria:
  - cargo test -p ruscadb --test join_spill --test join_spill_outer
  - cargo xtask trace / contract / audit verdes
rollback:
  - limitar el spill a INNER/LEFT; RIGHT/FULL vuelven al camino en memoria
sandbox:
  - cargo test -p ruscadb --test join_spill_outer -- --nocapture
---
# SPEC-0223 — Spill RIGHT/FULL

## Contexto

SPEC-0218 implementó spill para INNER y LEFT. RIGHT y FULL seguían cayendo al
camino en memoria, que puede agotar RAM. Esta extensión reutiliza las
particiones y añade el seguimiento de interiores emparejados.

## Diseño

- Se reutiliza `join/spill.rs`: particiones interiores/exteriores por hash.
- Cada partición lleva `HashSet<RecordId>` de interiores emparejados.
- Tras procesar el exterior:
  - RIGHT/FULL emiten `merge_inner_only` para ids no vistos.
  - FULL emite además `merge_outer_only` para exteriores sin match.
- La partición skew se resuelve con nested-loop streaming y el mismo set.

## Complejidad

```text
tiempo: O(N + M) + I/O de particiones
memoria: O(presupuesto) + O(ids de la partición)
```

## Invariantes

- Misma semántica que el camino en memoria.
- Ningún interior/exterior sin match se pierde o duplica.
- Limpieza RAII del directorio temporal.

## Evidencia

`crates/ruscadb/tests/join_spill_outer.rs`: 3 ACs (RIGHT, FULL, skew).
