---
id: SPEC-0211
feature: prepared_statements_ffi
status: implemented
owner: bindings-team
appetite_days: 5
maturity: real
boundaries:
  crates: [ruscadb-ffi, ruscadb, ruscadb-py, ruscadb-node, ruscadb-wasm]
  files:
    - crates/ruscadb-ffi/src/lib.rs
    - crates/ruscadb/src/prepared_api.rs
    - bindings/python/ruscadb.py
    - crates/ruscadb-py/src/lib.rs
    - crates/ruscadb-node/src/lib.rs
    - crates/ruscadb-wasm/src/lib.rs
  out_of_scope:
    - plan caching (ya existe SPEC-0203)
    - server-side prepare / protocolo de red
    - prepared statements de RQL con DDL
fr:
  - { id: FR-0211-01, desc: "ruscadb_prepare(handle, sql, out_stmt: *mut u64) -> c_int: valida y devuelve id estable" }
  - { id: FR-0211-02, desc: "ruscadb_execute_prepared(handle, stmt_id, params_json, out_buf, buf_len) -> c_int con params tipados" }
  - { id: FR-0211-03, desc: "ruscadb_prepare_free(handle, stmt_id) libera el statement del cache del handle" }
  - { id: FR-0211-04, desc: "ruscadb_capabilities() reporta los simbolos; drivers py/node exponen prepare/execute (WASM no tiene handle de motor, fuera de alcance)" }
  - { id: FR-0211-05, desc: "SELECT/DML/set-ops/CTE/joins/agregados/subconsultas con $n o ? reutilizan el AST parseado" }
nf:
  - { id: NF-0211-01, desc: "catch_unwind en la frontera: ningun panic cruza el ABI" }
  - { id: NF-0211-02, desc: "tabla de statements por handle con generacion (anti use-after-free) y cota LRU 128" }
  - { id: NF-0211-03, desc: "0 dependencias nuevas; params nunca interpolados en SQL (OWASP A03)" }
acceptance_criteria:
  - id: AC-0211-01
    given: una tabla con id=42 y un prepared "SELECT * FROM t WHERE id = $1"
    when: se ejecuta via FFI con {"type":"int","value":42}
    then: devuelve la fila 42 en el JSON de resultados
    test: test_ac_0211_01_ffi_roundtrip
  - id: AC-0211-02
    given: el mismo statement preparado una vez
    when: se ejecuta dos veces con params distintos (42 y 7)
    then: el AST se parsea una vez y se reutiliza; los resultados difieren
    test: test_ac_0211_02_plan_reuse
  - id: AC-0211-03
    given: un param de texto "1 OR 1=1"
    when: se ejecuta contra el statement
    then: se trata como valor literal: 0 filas extra (sin inyeccion)
    test: test_ac_0211_03_injection_is_value
  - id: AC-0211-04
    given: un statement que espera 1 parametro
    when: se ejecuta con 0 o 2 parametros
    then: devuelve RC_DOMAIN_ERROR con mensaje de aridad, sin abortar el proceso
    test: test_ac_0211_04_arity_error
  - id: AC-0211-05
    given: un handle invalido o un stmt_id desconocido
    when: se llama a prepare/execute_prepared
    then: devuelve RC_INVALID_HANDLE/RC_DOMAIN_ERROR sin desreferenciar memoria
    test: test_ac_0211_05_invalid_handle_and_stmt
  - id: AC-0211-06
    given: un statement preparado
    when: se libera y se vuelve a ejecutar o se libera dos veces
    then: la ejecucion devuelve error y el doble free no corrompe el cache
    test: test_ac_0211_06_free_lifecycle
  - id: AC-0211-07
    given: la DLL compilada con la feature
    when: se consulta ruscadb_capabilities y dlsym de los 3 simbolos
    then: los 3 aparecen como disponibles (hoy solo 19/21 simbolos del contrato)
    test: test_ac_0211_07_capabilities_parity
  - id: AC-0211-08
    given: el driver Python
    when: conn.prepare(sql) + stmt.execute(42)
    then: devuelve la misma fila que la API Rust (paridad observable)
    test: test_ac_0211_08_python_binding_parity
  - id: AC-0211-09
    given: el wrapper Node
    when: se inspeccionan sus simbolos y metodos
    then: expone prepare/executePrepared/prepareFree sobre el C-ABI
    test: test_ac_0211_09_node_binding_parity
exit_criteria:
  - cargo test -p ruscadb-ffi --test spec_0211 --all-features
  - cargo test -p ruscadb-py --all-features
  - cargo clippy --workspace --all-targets --all-features -- -D warnings
  - cargo xtask trace
  - cargo xtask contract
  - cargo mutants -p ruscadb-ffi mutation score >= 70%
rollback:
  - quitar los 3 simbolos del ABI y el flag de bindings; el resto del crate queda intacto (cambio aditivo)
sandbox:
  - cargo test -p ruscadb-ffi --test spec_0211
---

# SPEC-0211 — Prepared statements en el C-ABI (paridad engine ↔ FFI)

## Contexto

El motor ya implementa sentencias preparadas con parámetros tipados y reuso del
AST (SPEC-0166/0183/0184, `crates/ruscadb/src/prepared_api.rs`). El **C-ABI no
las expone**: la DLL verificada por SWARMIND exporta 19 de 21 símbolos del
contrato extendido y `ruscadb_prepare` / `ruscadb_execute_prepared` faltan, por
lo que todo driver que use la DLL (Python, Node, WASM, el harness) queda
limitado a SQL con literales interpolados.

Eso tiene dos consecuencias medibles:

1. **Seguridad**: obliga a interpolar valores en SQL; la mitigación estándar
   (OWASP A03: parameterized queries) queda fuera del alcance del driver.
2. **Coste**: cada ejecución re-parsea el SQL; PostgreSQL (extended query
   protocol: Parse/Bind/Execute), SQLite (`sqlite3_prepare_v2` + statement
   cache) y DuckDB separan preparación de ejecución justamente por esto.

## Superficie

Aditivo en `crates/ruscadb-ffi/src/lib.rs` (símbolos nuevos, sin romper el ABI
existente) + wrappers en `ruscadb-py`, `ruscadb-node` y `ruscadb-wasm`.
Fuera de alcance: plan caching (SPEC-0203), server-side prepare y DDL
preparado.

Contrato propuesto (los nombres y códigos siguen el estilo del ABI actual):

```c
int ruscadb_prepare(RuscadbHandle* h, const char* sql, uint64_t* out_stmt);
int ruscadb_execute_prepared(RuscadbHandle* h, uint64_t stmt,
                             const char* params_json,
                             char* out_buf, size_t buf_len);
int ruscadb_prepare_free(RuscadbHandle* h, uint64_t stmt);
```

`params_json` es un array de valores tipados, alineado con la forma externa ya
usada por `ruscadb_execute` (`{"type":"int|text|float|bool|null","value":...}`),
de modo que los drivers no necesitan una segunda convención de serialización.

## Notas de diseño

| Decisión | Alternativa descartada | Motivo |
|---|---|---|
| `stmt_id` opaco `u64` por handle | puntero al `PreparedStatement` | el ABI no debe exponer direcciones (use-after-free, ASLR leaks) |
| tabla por handle con generación + LRU 128 | cache global | aislamiento entre conexiones y cota de memoria explícita |
| params JSON tipados | parámetros posicionales binarios | reutiliza la convención del ABI y evita un segundo formato |
| errores con los RC existentes | códigos nuevos | compatibilidad de drivers y mensajes ya documentados |
| `catch_unwind` en cada símbolo | confiar en el llamador | invariante de SPEC-0010: ningún panic cruza el ABI |

Trazabilidad: `test_ac_0211_<nn>_*`; `cargo xtask trace` los enlaza con los AC.

## Estado de implementación (2026-11-30)

- Exportados `ruscadb_prepare`, `ruscadb_execute_prepared`,
  `ruscadb_prepare_free` y `ruscadb_capabilities` (JSON).
- Cache por handle con ids monótonos (nunca reutilizados), LRU 128; parámetros
  tipados `{"type":...}` o escalares JSON; `catch_unwind` en la frontera.
- Wrapper Python: `prepare`, `execute_prepared`, `prepare_free`,
  `PreparedStatement` y `Connection`.
- Tests `spec_0211` (9 ACs), incluida inyección como valor y ciclo de vida.
- Extensión 2026-12-02: AST completo para `SELECT` (joins, agregados,
  subconsultas, set-ops, CTE, derivadas), DML y `ON CONFLICT` con `$n`/`?`;
  WASM no se implementa: el módulo es stateless y no tiene handle de motor.

## Riesgos

- **Cobertura del AST**: `SELECT` (joins, agregados, ventanas, set-ops, CTE,
  derivadas y subconsultas), `INSERT`/`UPDATE`/`DELETE` y `ON CONFLICT` con
  marcadores `$n` o `?`; solo cae al texto si el parser no produce una sentencia
  bindeable.
- **Doble formato de parámetros**: si el binding usa JSON y el motor usa
  `ParamValue`, el mapeo debe ser total (incluido `null` y float). Cubierto por
  AC-0211-08.
- **Ciclo de vida**: liberar un statement en uso por otra hebra exige el mismo
  modelo de generación que los handles (AC-0211-06 + miri).
- **ABI congelado**: los símbolos son aditivos; una DLL antigua sigue
  funcionando porque los drivers consultan `ruscadb_capabilities` antes de
  usarlos (comportamiento ya implementado en SWARMIND).
