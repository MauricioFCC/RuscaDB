# Frontera: camino de escritura por lotes (2026-11-30)

> Cierra el gap de rendimiento de escritura de RuscaDB (SPEC-0212) y expone
> prepared statements en el C-ABI (SPEC-0211, dependencia de SWARMIND).

## 1. Research SOTA — fuentes leídas

| Fuente | URL | Aporte |
|---|---|---|
| PostgreSQL 19 — WAL Configuration | https://www.postgresql.org/docs/current/wal-configuration.html | `XLogFlush` en commit, group commit con `commit_delay`, amortización del fsync |
| SQLite — Write-Ahead Logging | https://sqlite.org/wal.html | un commit = un registro en WAL; sync por transacción, no por sentencia |
| SQLite FAQ #19 | https://www.sqlite.org/faq.html#q19 | decenas de transacciones/s vs 50k inserts/s; `BEGIN...COMMIT` amortiza el coste |
| DuckDB — Appender | https://duckdb.org/docs/stable/data/appender.html | ingesta por lotes fuera del parser SQL |
| PostgreSQL — Extended Query | https://www.postgresql.org/docs/current/protocol-flow.html | Parse/Bind/Execute separa preparación de ejecución |
| HNSW (Malkov & Yashunin, 2020) | https://arxiv.org/abs/1603.09320 | inserción esperada O(log n); el rebuild CSR del grafo es O(V+E) |
| Arrow / DataFusion | https://arrow.apache.org/docs/ | lotes como unidad de escritura; menos overhead por fila |

## 2. Hipótesis comparadas

| # | Estrategia | Throughput | Memoria | Complejidad | Riesgo |
|---|---|---|---|---|---|
| H1 | Mantener insert por fila (auto-commit) | 1 commit/fsync por fila | O(1) | nula | O(n) fsync ⇒ latencia dominada por disco |
| H2 | `BEGIN` + N inserts + `COMMIT` (elegida) | 1 fsync por transacción | O(1) por fila | baja: reusa `active_tx` | un crash pre-commit pierde el lote (correcto) |
| H3 | `insert_batch` con staging + un `insert_many` | 1 fsync + 1 catálogo + 1 build por lote | O(n) staging | media | presupuesto de memoria del lote |
| H4 | Ingesta binaria/Arrow por lotes | máxima | O(lote) | alta: formato nuevo | rompe la forma JSON del ABI |

**Decisión:** H2 + H3. El motor ya tenía `Database::insert_many` (SPEC-0027)
con validación previa, una carga de catálogo y un `finalize()`; faltaba
exponerlo por el C-ABI y permitir transacciones explícitas. H4 se difiere
porque exige un formato binario nuevo y no es necesario para el cliente actual.

## 3. Diseño

```text
ruscadb_begin(h)                 -> Database::begin (TxId MVCC)
ruscadb_insert_batch(h, t, js)   -> parse JSON -> Vec<Record>
                                    -> Database::insert_many (valida todo antes de escribir)
                                    -> un save_catalog + un finalize (CSR)
                                    -> un commit/fsync
ruscadb_commit(h)                -> Database::commit (WAL-first)
```

Invariantes:

- **Atomicidad**: `insert_many` valida esquema/ingesta de todas las filas antes
  de tocar el heap; si una falla, el ABI hace `rollback()` y no queda fila
  parcial.
- **Durabilidad**: un único frame `Commit` con todas las páginas sucias; el
  replay del WAL reconstruye el lote completo.
- **Índices**: `index_record` por fila (HNSW/texto) y **un** `finalize()` por
  lote para el CSR; el contador `Database::index_build_count` lo verifica.
- **Seguridad**: parámetros tipados (`ParamValue`) renderizados como literales
  escapados; nunca se concatena SQL del cliente.

Complejidad (N filas, K columnas, D dimensiones):

```text
insert por fila:  N · (commit + fsync + catalog load/save + finalize)
                  = O(N · (P + N))  ≈ O(N²) si el catálogo crece con N
insert_batch:     O(N·K + N·D) parseo/índices + O(P) commit + O(V+E) CSR
                  = O(N·(K+D) + P + V + E)
```

Antes: 200→300 filas (+50 %) costaba +55 % por fila y 1 000 filas ~216 s
(medición SWARMIND de la DLL previa). Después: un lote de 2 000 filas verifica
roundtrip y el test de linealidad exige `t(2N)/t(N) ≤ 2.5`.

## 4. Gap analysis

| Gap | Acción |
|---|---|
| Sin `ruscadb_begin` en el ABI | símbolo nuevo + rechazo de transacción anidada |
| Sin inserción por lote | `ruscadb_insert_batch` con `insert_many` |
| Índice CSR reconstruido por fila | `finalize()` una vez + contador observable |
| Vectores `1e-05`/`1e+20` no parseaban | `read_number` acepta exponente |
| Prepared statements solo en Rust (SPEC-0211) | `prepare`/`execute_prepared`/`free` + LRU 128 |
| Paridad Python | `prepare`, `execute_prepared`, `PreparedStatement`, `Connection` |

## 5. No aplicado

- **Ingesta binaria/Arrow**: requiere un formato nuevo; el ABI JSON es el
  contrato vigente.
- **Bulk-build de HNSW**: la inserción HNSW ya es O(log n) esperada; el coste
  cuadrático estaba en el rebuild CSR y el catálogo.
- **Node/WASM prepared**: el wrapper Node y el módulo WASM no se tocaron en este
  ciclo; el contrato C-ABI queda listo para que los expongan.
- **Reutilización de AST en prepared**: el binding fija el texto y renderiza
  literales; el `plan_cache` sigue indexado por SQL renderizado, de modo que
  valores distintos pueden re-planificar. Optimizarlo exige un AST con huecos.
- **Spill de transacciones enormes**: el staging es O(n) en memoria; un lote
  mayor que el presupuesto debe partirse (documentado).
- **Compresión de WAL**: fuera de alcance de SPEC-0212.
