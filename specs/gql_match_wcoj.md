---
id: SPEC-0246
feature: gql_match_wcoj
status: proposed
maturity: placeholder
owner: graph-team
appetite_days: 22
boundaries:
  crates: [ruscadb-query, ruscadb-graph, ruscadb]
  files:
    - crates/ruscadb-query/src/parser.rs
    - crates/ruscadb-graph/src/
    - crates/ruscadb/tests/gql_match_wcoj.rs
  out_of_scope: [GQL completo ISO, distributed, RDF stores]
fr:
  - { id: FR-0246-01, desc: "MATCH declarativo de patrones (vertices/aristas con labels y propiedades) sobre CSR, con reescritura a BFS/joins" }
  - { id: FR-0246-02, desc: "asociacion/eliminacion de patrones simples (triangulos, caminos) con protocolo de ejecucion por niveles" }
  - { id: FR-0246-03, desc: "Worst-Case Optimal Join (WCOJ) para consultas ciclicas sobre el grafo y tablas relacionadas" }
  - { id: FR-0246-04, desc: "EXPLAIN mostrar el plan de matching y metricas de filas intermedias" }
nf:
  - { id: NF-0246-01, desc: "resultado identico a expandir el patron en RELATE/TRAVERSE por niveles; sin duplicar/omitir filas" }
  - { id: NF-0246-02, desc: "coste O(E + V) en patrones aciclicos; mejora medible vs nested-loop en triangulos densos" }
acceptance_criteria:
  - id: AC-0246-01
    given: un grafo con etiquetas y propiedades
    when: se ejecuta MATCH de un camino de 2-3 saltos
    then: devuelve las mismas filas que el oraculo TRAVERSE
    test: test_ac_0246_01_match_path_equivalence
  - id: AC-0246-02
    given: un grafo con triangulos densos
    when: se busca un triangulo con MATCH
    then: el plan usa WCOJ y el conteo coincide con fuerza bruta
    test: test_ac_0246_02_triangle_wcoj
  - id: AC-0246-03
    given: un patron con propiedades de arista
    when: se ejecuta MATCH
    then: el filtro se aplica por indice y no por scan completo
    test: test_ac_0246_03_edge_property_pushdown
exit_criteria:
  - cargo test -p ruscadb --test gql_match_wcoj
  - bench triangulos/paths vs nested-loop
  - cargo xtask trace / contract / audit
---

# SPEC-0246 — MATCH declarativo (PGQ/GQL-lite) y WCOJ

## Contexto

El grafo se consulta con `RELATE`, paths `->label->` y BFS por niveles
(SPEC-0185) más algoritmos de grafo; no existe `MATCH` declarativo ni joins
worst-case optimal (WCOJ). El audit M17 lo propone como brecha frente a
SurrealDB/GQL y SQL/PGQ.

## Propuesta

- Gramática `MATCH (a:Label {prop: v})-[e:EDGE]->(b)` con WHERE y
  proyección; el planner la reescribe a scans sobre CSR + joins.
- Eliminación de patrones cíclicos con WCOJ (Generic Join) usando índices de
  aristas; fallback a BFS/nested-loop si no aplica.
- Reglas de coste con estadísticas de grados por etiqueta (SPEC-0201).

## Complejidad

- Patrón acíclico: O(E + V) con semijoin/join por índice.
- Triángulo: O(m^{3/2}) esperado con WCOJ frente a O(sum deg²) del
  nested-loop.

## Riesgos

- Gramática GQL amplia: recortar a subset documentado (MATCH, WHERE, RETURN).
- Atributos de arista sobre tabla interna (SPEC-0193): pushdown cuidadoso.
