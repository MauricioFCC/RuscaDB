---
id: SPEC-0237
feature: sql_completeness
status: proposed
maturity: placeholder
owner: query-team
appetite_days: 25
boundaries:
  crates: [ruscadb-query, ruscadb-fvs, ruscadb-btree, ruscadb]
  files:
    - crates/ruscadb-query/src/parser.rs
    - crates/ruscadb-query/src/ast.rs
    - crates/ruscadb/src/join.rs
    - crates/ruscadb/tests/sql_completeness.rs
  out_of_scope: [full SQL:2023, stored procedures, triggers]
fr:
  - { id: FR-0237-01, desc: "JOIN de 3+ tablas, no-equi y multi-condicion con join graph reorder cost-based" }
  - { id: FR-0237-02, desc: "subconsultas correlacionadas y LATERAL/APPLY" }
  - { id: FR-0237-03, desc: "MERGE declarativo (SQL:2003) y ORDER BY multi-clave con NULLS FIRST/LAST" }
  - { id: FR-0237-04, desc: "indice GIN-like para operadores ->/@> y covering/expression indexes" }
nf:
  - { id: NF-0237-01, desc: "plan estable y resultados canonicos; coste O(n) por lookup de indice" }
  - { id: NF-0237-02, desc: "sin regresion de sintaxis RQL existente; errores tipados con posicion" }
acceptance_criteria:
  - id: AC-0237-01
    given: 3 tablas y un JOIN con condicion no-equi
    when: se ejecuta
    then: el resultado coincide con el oraculo SQL y EXPLAIN muestra el orden elegido
    test: test_ac_0237_01_multi_join_non_equi
  - id: AC-0237-02
    given: una subconsulta correlacionada y un LATERAL
    when: se ejecuta
    then: devuelve las mismas filas que el oraculo con contexto por fila
    test: test_ac_0237_02_correlated_lateral
  - id: AC-0237-03
    given: sentencias MERGE y ORDER BY multi-clave con NULLS LAST
    when: se ejecutan
    then: semantica y orden identicos al oraculo
    test: test_ac_0237_03_merge_order_nulls
  - id: AC-0237-04
    given: consultas con -> y @> sobre JSON
    when: existe indice GIN-like
    then: el planner lo usa (EXPLAIN) y el resultado coincide con scan completo
    test: test_ac_0237_04_json_gin_and_covering
exit_criteria:
  - cargo test -p ruscadb --test sql_completeness
  - corpus sqllogictest subset (ver SPEC-0245)
  - cargo xtask trace / contract / audit
---

# SPEC-0237 — Completitud SQL: joins, subconsultas, MERGE, orden y índices

## Contexto

El parser actual solo admite un `JoinClause` opcional (2 tablas, igualdad) y
una clave en ORDER BY; SPEC-0162 deja correlacionadas/LATERAL fuera, SPEC-0044
deja índices GIN fuera y SPEC-0096 no cubre keyset. El audit M8 agrupa estas
brechas de paridad SQL.

## Propuesta

1. Gramática y AST para N joins con condición arbitraria (multi-condición,
   no-equi); planner con join graph y reordenamiento cost-based (extiende
   SPEC-0153).
2. Subconsultas correlacionadas y LATERAL como operador por fila con caché
   de expresión y límites de anidación.
3. MERGE (INSERT/UPDATE/DELETE en una sentencia) e ORDER BY de varias claves
   con NULLS FIRST/LAST.
4. Índice GIN-like (posting list por path JSON) para `->`/`@>` y soporte de
   índices de expresión/covering si el planner puede usarlos.
5. Compatibilidad: la sintaxis RQL existente y los tests actuales mandan.

## Complejidad

- Join de k relaciones: coste guiado por estadísticas (SPEC-0201); con
  igualdad O(n log n) o gracia con spill (SPEC-0230).
- Correlacionadas: O(filas outer × coste(inner)) con posible semi-join
  decorrelación como optimización posterior.

## Riesgos

- Explosión combinatoria de planes: límite de ordenaciones y fallback greedy.
- Índice JSON y covering: formato versionado en disco.

## Fuera de alcance

WCOJ para joins cíclicos (SPEC-0246), compatibilidad SQL:2023 completa y
procedimientos almacenados/triggers.
