---
id: SPEC-0230
feature: spill_to_disk
status: proposed
maturity: placeholder
owner: query-team
appetite_days: 21
boundaries:
  crates: [ruscadb, ruscadb-storage]
  files:
    - crates/ruscadb/src/executor/
    - crates/ruscadb/src/join/spill.rs
    - crates/ruscadb/src/table_api.rs
    - crates/ruscadb/tests/spill.rs
  out_of_scope: [sort-merge join, spill distribuido, compresion de spill, GPU]
fr:
  - { id: FR-0230-01, desc: "external merge sort para ORDER BY sin LIMIT con runs de tamano budget/2 y k-way merge con heap; memoria O(budget)" }
  - { id: FR-0230-02, desc: "hash aggregation con spill (Grace) para GROUP BY con reparticion recursiva si una particion excede el presupuesto" }
  - { id: FR-0230-03, desc: "keyset pagination SQL (WHERE (k) > (last_k) ORDER BY k LIMIT n) y estado de cursor compatible con resumable_cursor" }
  - { id: FR-0230-04, desc: "streaming de agregados y JOIN con spill reutilizando join/spill (SPEC-0218/0223) y metricas spill_bytes/spill_runs" }
nf:
  - { id: NF-0230-01, desc: "dataset 10x RAM completa sin OOM; overhead spill <= 3x cuando cabe en memoria" }
  - { id: NF-0230-02, desc: "limpieza RAII de temporales incluso ante error/panic; base operativa tras abortar" }
  - { id: NF-0230-03, desc: "resultado canonico identico al camino en memoria (mismas filas y mismo orden)" }
acceptance_criteria:
  - id: AC-0230-01
    given: ORDER BY sin LIMIT sobre 1M filas con budget de 64 MiB
    when: se ejecuta
    then: el resultado coincide con el oraculo en memoria y el peak RSS <= budget x 1.1
    test: test_ac_0230_01_external_sort_matches_oracle
  - id: AC-0230-02
    given: GROUP BY con cardinalidad alta cuyo estado excede el presupuesto
    when: se ejecuta con spill
    then: agregados identicos al oraculo y al menos una particion derramada
    test: test_ac_0230_02_hash_agg_spill_equivalence
  - id: AC-0230-03
    given: inserciones concurrentes entre paginas de keyset pagination
    when: se pide la pagina siguiente con (k) > (last_k)
    then: sin duplicados ni saltos y orden estable
    test: test_ac_0230_03_keyset_pagination_stable
  - id: AC-0230-04
    given: un error de E/S a mitad del spill
    when: se aborta la query
    then: no quedan temporales y otra query opera con normalidad
    test: test_ac_0230_04_spill_cleanup_on_error
exit_criteria:
  - cargo test -p ruscadb --test spill
  - proptest de equivalencia spill vs memoria
  - bench sort/agg/join con presupuesto fijo
---

# SPEC-0230 — Spill a disco para sort, agregación y paginación keyset

## Contexto

El spill de hash join ya existe para INNER/LEFT/RIGHT/FULL (SPEC-0218 y
SPEC-0223). Quedan fuera:

- `ORDER BY` sin `LIMIT`: `execute_stream` solo soporta top-k con `LIMIT`
  (SPEC-0226) y materializa el resto.
- `GROUP BY`/agregación: el estado de agregación crece con la cardinalidad.
- paginación keyset estable: `LIMIT/OFFSET` (SPEC-0096) no evita duplicados
  ni saltos bajo inserciones concurrentes.
- streaming de agregados/JOIN con spill.

## Propuesta

1. **External merge sort**: dividir la entrada en runs de `budget/2`, ordenar
   cada run en memoria y persistirlo; k-way merge con heap de tamaño `k`.
   Para `ORDER BY ... LIMIT n` reutilizar top-k (SPEC-0226) sin spill.
2. **Grace hash aggregation**: particionar por hash de claves de grupo a
   ficheros temporales; agregar por partición; repartición recursiva con hash
   semilla si una partición excede el presupuesto.
3. **Keyset pagination**: API/SQL basada en cursor existente, con orden
   determinista y soporte de orden compuesto.
4. **Spill compartido**: interfaz común con `join/spill.rs` (`SpillDir` RAII,
   limpieza idempotente, `temp_file_limit`, métricas).

## Complejidad

- Sort: O(n log n) tiempo, O(n/B) I/O, memoria O(B).
- Grace aggregation: O(n) esperado con repartición acotada; O(n log_P n) en
  sesgo extremo.
- Memory: O(presupuesto) acotada; I/O temporal proporcional a la partición.

## Invariantes

- Mismo conjunto/orden que el camino sin spill (oráculo congelado).
- Ningún temporal sobrevive al éxito o error de la query.
- Sin cambios al formato persistido ni al WAL (temporales efímeros).

## Riesgos

- Particiones sesgadas → fallar cerrado con error tipado antes de OOM.
- Interacción con transacciones MVCC: el spill usa el snapshot fijado al
  inicio de la query; no participa del WAL.
