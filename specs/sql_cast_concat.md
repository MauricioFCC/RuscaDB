---
id: SPEC-0225
feature: sql_cast_concat
status: implemented
maturity: real
owner: query-team
appetite_days: 5
boundaries:
  crates: [ruscadb-query, ruscadb]
  files:
    - crates/ruscadb-query/src/ast.rs
    - crates/ruscadb-query/src/parser.rs
    - crates/ruscadb/src/executor/eval.rs
    - crates/ruscadb/tests/cast_concat.rs
  out_of_scope:
    - CAST con zona horaria/decimal exacto
    - CONCAT_WS y funciones de formato
    - coerción implícita general
fr:
  - { id: FR-0225-01, desc: "CAST(expr AS INT|FLOAT|TEXT|BOOL) en filtros y proyecciones" }
  - { id: FR-0225-02, desc: "CONCAT(a,b,...) con al menos 2 argumentos y propagación de NULL" }
  - { id: FR-0225-03, desc: "errores tipados ante conversiones inválidas" }
nf:
  - { id: NF-0225-01, desc: "sin dependencias nuevas; evaluación O(longitud) por fila" }
  - { id: NF-0225-02, desc: "CAST/CONCAT componen con CASE/COALESCE y filtros 3VL" }
acceptance_criteria:
  - id: AC-0225-01
    given: una tabla con id entero y name texto
    when: se proyecta CONCAT(name, '-', CAST(id AS TEXT))
    then: devuelve el texto concatenado
    test: test_ac_0225_01_concat_cast_text
  - id: AC-0225-02
    given: un filtro WHERE CAST(id AS TEXT) = '2'
    when: se ejecuta
    then: filtra la fila correcta
    test: test_ac_0225_02_cast_filter
  - id: AC-0225-03
    given: CAST(name AS INT) con texto no numérico
    when: se ejecuta
    then: devuelve TypeMismatch accionable
    test: test_ac_0225_03_cast_invalid
exit_criteria:
  - cargo test -p ruscadb --test cast_concat
  - cargo xtask trace / contract / audit verdes
rollback:
  - eliminar Expr::Cast/Concat y el parseo; el resto de RQL sigue
sandbox:
  - cargo test -p ruscadb --test cast_concat -- --nocapture
---
# SPEC-0225 — CAST / CONCAT

## Contexto

RQL no tenía conversiones explícitas ni concatenación de texto. Se añaden como
expresiones escalares del IR, disponibles en `WHERE`, proyecciones y `CASE`.

## Diseño

- `Expr::Cast { expr, target: CastType }` con `Int|Float|Text|Bool`.
- `Expr::Concat(Vec<Expr>)` con al menos 2 argumentos; `NULL` propaga.
- Parser: `CAST(expr AS tipo)` y `CONCAT(a, b, ...)`.
- Evaluador: conversiones explícitas; texto canónico para `TEXT`.
- `CAST`/`CONCAT` se validan en `validate_filter_columns` y se reescriben en
  prepared/variables.

## Complejidad

`O(1)` por conversión; `O(total de caracteres)` por concat. Sin dependencias.

## Evidencia

`crates/ruscadb/tests/cast_concat.rs`: 3 ACs.
