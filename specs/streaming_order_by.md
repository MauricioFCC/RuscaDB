---
id: SPEC-0226
feature: streaming_order_by_topk
status: implemented
maturity: real
owner: query-team
appetite_days: 4
boundaries:
  crates: [ruscadb]
  files:
    - crates/ruscadb/src/table_api.rs
    - crates/ruscadb/tests/stream_order.rs
  out_of_scope:
    - streaming de JOIN/agregados/GROUP BY
    - ORDER BY sin LIMIT (requiere materializar o spill completo)
    - expresiones en ORDER BY
fr:
  - { id: FR-0226-01, desc: "execute_stream acepta ORDER BY con LIMIT y memoria acotada al top-k" }
  - { id: FR-0226-02, desc: "soporta ASC/DESC y OFFSET sobre el top-k, con la misma semántica que execute" }
  - { id: FR-0226-03, desc: "ORDER BY sin LIMIT sigue rechazado con error accionable" }
nf:
  - { id: NF-0226-01, desc: "memoria O(offset + limit), no O(filas); tiempo O(n·k log k)" }
  - { id: NF-0226-02, desc: "no materializa el resultado completo y respeta filtro/snapshot" }
acceptance_criteria:
  - id: AC-0226-01
    given: una tabla y ORDER BY id DESC LIMIT 5
    when: se ejecuta con execute_stream
    then: entrega los 5 mayores ids en orden descendente
    test: test_ac_0226_01_stream_order_desc
  - id: AC-0226-02
    given: ORDER BY con LIMIT y OFFSET
    when: se compara con execute
    then: mismas filas y orden
    test: test_ac_0226_02_stream_order_offset
  - id: AC-0226-03
    given: ORDER BY sin LIMIT
    when: se abre el stream
    then: devuelve TypeMismatch accionable
    test: test_ac_0226_03_stream_order_requires_limit
exit_criteria:
  - cargo test -p ruscadb --test stream_order
  - cargo xtask trace / contract / audit verdes
rollback:
  - quitar la rama top-k y volver a rechazar ORDER BY en execute_stream
sandbox:
  - cargo test -p ruscadb --test stream_order -- --nocapture
---
# SPEC-0226 — ORDER BY top-k en streaming

## Contexto

`execute_stream` rechazaba `ORDER BY` porque ordenar exige ver todas las filas.
Con `LIMIT`, un top-k acotado permite streaming real con memoria `O(k)`.

## Diseño

- `reject_non_streamable` acepta `ORDER BY` solo si hay `LIMIT`.
- Se mantiene un `Vec<(clave, Row)>` de tamaño `OFFSET+LIMIT`; cada fila nueva
  se inserta y se recorta al top-k.
- Al final se ordena el top-k y se entregan las filas tras `OFFSET`.
- Clave tomada de `Record.scalars` (no de la proyección) para permitir ordenar
  por columnas no proyectadas.

## Complejidad

```text
memoria: O(OFFSET + LIMIT)
tiempo:  O(n · k log k) con k = OFFSET+LIMIT (k pequeño)
```

## Límites

- `ORDER BY` sin `LIMIT`: se rechaza (requiere spill completo; follow-up).
- JOIN/agregados/ventanas siguen fuera de `execute_stream`.

## Evidencia

`crates/ruscadb/tests/stream_order.rs`: 3 ACs.
