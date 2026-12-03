//! API relacional de la fachada (SPEC-0012, FR-0012-05/06).
//!
//! Extiende [`Database`] con `create_table`, `insert` (con **auto-commit**
//! documentado: cada inserción valida el esquema, mantiene el índice,
//! persiste el catálogo y confirma vía WAL-first), `create_index` y
//! `execute` (texto RQL → filas). El catálogo se carga de forma diferida
//! desde la página 0 en cada operación: reabrir la base recupera tablas,
//! filas e índices sin estado en memoria.

use std::collections::{BTreeMap, BTreeSet};

use ruscadb_core::{
    Edge, EdgeSet, Embedding, EmbeddingMeta, Metric, Record, RecordId, RecordMeta, RuscaError,
    ScalarMap, ScalarValue,
};
use ruscadb_query::limits::IMPLICIT_LIMIT;
use ruscadb_query::{
    Cte, Expr, RecordRef, RelateConflict, Select, SetOpKind, Statement, parse_script,
    parse_statement,
};
use ruscadb_storage::PageId;
use ruscadb_txn::Snapshot;

use crate::catalog::{Catalog, ColumnDef, ColumnType, TableDef};
use crate::database::Database;
use crate::edge_meta::{
    EDGE_META_TABLE, edge_key, edge_meta_scalars, lookup_edge_meta, parse_payload,
};
use crate::executor::{
    Plan, Row, VirtualTable, execute_select_at_ctx, filter_selectivity, full_scan_warning,
    is_visible, keeps_row, materialize_subqueries_ctx, plan_for, project_row, scan_cost,
    strategy_name,
};
use crate::heap::{blank_slotted_page, heap_for_each, heap_insert, heap_scan};
use crate::index::index_insert;
use crate::indexes::TableIndexes;

/// Indica si un filtro contiene `MATCH` en cualquier nivel lógico.
///
/// Args:
///     expression: Filtro `WHERE` (opcional).
///
/// Returns:
///     `true` si hay un `MATCH` bajo `AND`/`OR`/`NOT`.
fn has_match(expression: Option<&Expr>) -> bool {
    match expression {
        Some(Expr::Match { .. }) => true,
        Some(Expr::And(left, right) | Expr::Or(left, right)) => {
            has_match(Some(left)) || has_match(Some(right))
        }
        Some(Expr::Not(inner)) => has_match(Some(inner)),
        _ => false,
    }
}

impl Database {
    /// Crea una tabla con su esquema y reserva su primera página de heap.
    ///
    /// Confirma la operación (WAL-first) antes de retornar.
    ///
    /// Args:
    ///     name: Nombre de la tabla (no vacío, único).
    ///     columns: Esquema (nombres únicos y no vacíos).
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el nombre/columnas son inválidos
    ///     o la tabla ya existe.
    pub fn create_table(&mut self, name: &str, columns: Vec<ColumnDef>) -> Result<(), RuscaError> {
        self.ensure_writable("create_table")?;
        self.mark_mutated();
        validate_schema(name, &columns)?;
        let mut catalog = Catalog::load(self)?;
        if catalog.contains(name) {
            return Err(RuscaError::InvalidConfig(format!(
                "la tabla '{name}' ya existe en el catálogo (elige otro nombre)"
            )));
        }
        let heap_start = self.allocate_page(&mut catalog);
        catalog.register_table_at(name, columns, heap_start)?;
        self.write_page(&blank_slotted_page(heap_start))?;
        if self.active_tx.is_some() {
            catalog.save_pages(self)?;
        } else {
            catalog.save(self)?;
        }
        self.indexes
            .insert(name.to_string(), TableIndexes::default());
        Ok(())
    }

    /// Registra (o actualiza) un modelo de embedding permitido (SPEC-0032).
    ///
    /// Activa la allowlist de la base: desde este punto `insert_record` valida
    /// el `vector` de cada [`Record`] contra el modelo (`model_id`, `dim`,
    /// `metric`; invariante SI-2) y fija `meta.embedding_version` con `version`.
    /// Con el registro vacío no hay validación (compatibilidad, NF-0032-01).
    ///
    /// El registro es **en memoria**: no se persiste y se pierde al reabrir.
    ///
    /// Args:
    ///     model_id: Identificador del modelo (no vacío).
    ///     dim: Dimensión esperada del vector (`>= 1`).
    ///     metric: Métrica de distancia esperada.
    ///     version: Versión del modelo (ADR-009).
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si `model_id` está vacío o `dim == 0`.
    pub fn register_model(
        &mut self,
        model_id: &str,
        dim: usize,
        metric: Metric,
        version: u32,
    ) -> Result<(), RuscaError> {
        // RBAC (SPEC-0066): registrar modelos es administración.
        self.require_admin("register_model")?;
        self.registry.register(model_id, dim, metric, version)?;
        // Persistencia del registry (SPEC-0064): <data>.models.json.
        self.persist_registry()?;
        self.note_audit("register_model", model_id);
        Ok(())
    }

    /// Inserta una fila con solo escalares (azúcar sobre [`Database::insert_record`]).
    ///
    /// Crea un [`Record`] nuevo (id ULID, sin vector/aristas) y delega: valida
    /// el esquema (con coerción `Int→Float`), persiste en el heap, mantiene el
    /// índice secundario y los índices derivados, y confirma (WAL-first).
    ///
    /// Args:
    ///     table: Tabla destino.
    ///     scalars: Valores por columna.
    ///
    /// Returns:
    ///     El [`RecordId`] generado para la fila.
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] si la tabla no existe;
    ///     [`RuscaError::ColumnNotFound`] si falta/sobra una columna;
    ///     [`RuscaError::TypeMismatch`] si un valor no pertenece a su columna.
    pub fn insert(&mut self, table: &str, scalars: ScalarMap) -> Result<RecordId, RuscaError> {
        self.ensure_writable("insert")?;
        let record = Record {
            id: RecordId::new(),
            scalars,
            doc: None,
            edges: EdgeSet::default(),
            vector: None,
            blob: None,
            meta: RecordMeta::default(),
        };
        self.insert_record(table, record)
    }

    /// Inserta una fila relacional con su embedding (SPEC-0182, P1.3).
    ///
    /// Es la via publica para que un cliente que trabaja con [`ScalarMap`]
    /// asocie un vector a la fila: el embedding se persiste en `Record.vector`
    /// (el mismo campo que resuelve `SELECT ... KNN <col> <|k|> [...]`).
    ///
    /// Args:
    ///     table: Tabla destino.
    ///     scalars: Columnas relacionales.
    ///     embedding: Vector + metadata (modelo, dimension y metrica).
    ///
    /// Returns:
    ///     El [`RecordId`] generado.
    ///
    /// Errors:
    ///     Las de [`Self::insert_record`] (tabla/columnas, allowlist y WAL).
    pub fn insert_with_vector(
        &mut self,
        table: &str,
        scalars: ScalarMap,
        embedding: Embedding,
    ) -> Result<RecordId, RuscaError> {
        self.ensure_writable("insert_with_vector")?;
        let record = Record {
            id: RecordId::new(),
            scalars,
            doc: None,
            edges: EdgeSet::default(),
            vector: Some(embedding),
            blob: None,
            meta: RecordMeta::default(),
        };
        self.insert_record(table, record)
    }

    /// Inserta una fila relacional construyendo el embedding desde sus partes.
    ///
    /// Atajo de [`Self::insert_with_vector`] para clientes que no quieren
    /// importar [`Embedding`]: valida la dimension con [`Embedding::new`].
    ///
    /// Args:
    ///     table: Tabla destino.
    ///     scalars: Columnas relacionales.
    ///     values: Componentes del vector.
    ///     meta: Metadata del modelo (`model_id`, `dim`, `metric`).
    ///
    /// Returns:
    ///     El [`RecordId`] generado.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si `meta.dim` no coincide; las de
    ///     [`Self::insert_record`].
    pub fn insert_with_embedding(
        &mut self,
        table: &str,
        scalars: ScalarMap,
        values: Vec<f32>,
        meta: EmbeddingMeta,
    ) -> Result<RecordId, RuscaError> {
        let embedding = Embedding::new(values, meta)?;
        self.insert_with_vector(table, scalars, embedding)
    }

    /// Inserta un [`Record`] completo y alimenta los índices derivados.
    ///
    /// Persiste en el heap los escalares, el embedding (`vector`) y las aristas
    /// (`edges`) **tal como vienen**, conservando el `record.id` (necesario
    /// para que `edges.out` referencie a otros registros). Además de mantener
    /// el índice secundario de escalares (SPEC-0012), actualiza los índices en
    /// memoria de la tabla: HNSW (vectores), CSR (aristas salientes) e inverso
    /// (columnas `TEXT`). Confirma con auto-commit WAL-first.
    ///
    /// MVCC (SPEC-0019): estampa `meta.created_tx` con la transacción activa
    /// ([`Database::begin`]) o con una transacción de auto-commit que se publica
    /// tras el commit; además estampa `meta.lsn` con el próximo LSN del WAL.
    ///
    /// Allowlist de modelos (SPEC-0032, invariante SI-2): si el registro
    /// (`vector`) trae metadata de modelo y la allowlist está activa
    /// ([`Database::register_model`]), se valida `model_id`/`dim`/`metric` y se
    /// fija `meta.embedding_version` con la versión registrada. Sin modelos
    /// registrados el comportamiento previo se conserva (NF-0032-01).
    ///
    /// Args:
    ///     table: Tabla destino.
    ///     record: Registro completo (scalars + vector + edges).
    ///
    /// Returns:
    ///     El [`RecordId`] del registro insertado (el mismo de `record`).
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] si la tabla no existe;
    ///     [`RuscaError::ColumnNotFound`] si falta/sobra una columna escalar;
    ///     [`RuscaError::TypeMismatch`] si un escalar no pertenece a su columna;
    ///     [`RuscaError::InvalidConfig`] si el vector no cumple la allowlist
    ///     (modelo no registrado o `dim`/`metric` incompatibles);
    ///     [`RuscaError::DimensionMismatch`] si un vector rompe la dimensión
    ///     del índice de la tabla.
    pub fn insert_record(
        &mut self,
        table: &str,
        mut record: Record,
    ) -> Result<RecordId, RuscaError> {
        self.ensure_writable("insert_record")?;
        self.mark_mutated();
        let (tx, is_auto_commit) = match self.active_tx {
            Some(tx) => (tx, false),
            None => (self.txn.begin(), true),
        };
        record.meta.created_tx = tx;
        record.meta.lsn = self.wal.next_lsn();
        // RBAC (SPEC-0066): escribir datos requiere rol Write o superior.
        self.require_write("insert")?;
        // Gates de ingesta configurados (SPEC-0064): tamaño y registry.
        self.enforce_ingestion_gates(table, &record)?;
        apply_registry(self, &mut record)?;
        let mut catalog = Catalog::load(self)?;
        let definition = catalog.get(table)?.clone();
        record.scalars = validate_scalars(&definition, table, record.scalars)?;
        let locator = heap_insert(self, &mut catalog, table, &record)?;
        self.primary_insert(table, record.id, locator)?;
        maintain_index(self, &mut catalog, table, &record, locator)?;
        let entry = self.indexes.entry(table.to_string()).or_default();
        entry.index_record(&record, &definition)?;
        entry.finalize();
        self.save_catalog(&mut catalog)?;
        if is_auto_commit {
            self.txn.commit(tx)?;
        }
        self.note_audit("insert", table);
        // Coherencia del caché (SPEC-0069): una escritura invalida entradas.
        self.invalidate_semantic_cache();
        Ok(record.id)
    }

    /// Elimina el índice secundario de `table.column` (SPEC-0205).
    ///
    /// Args:
    ///     table: Tabla destino.
    ///     column: Columna indexada.
    ///
    /// Returns:
    ///     `Ok(true)` si se eliminó; `false` si no existía.
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] si la tabla no existe; errores de E/S.
    pub fn drop_index(&mut self, table: &str, column: &str) -> Result<bool, RuscaError> {
        self.ensure_writable("drop_index")?;
        self.require_write("drop_index")?;
        self.mark_mutated();
        let mut catalog = Catalog::load(self)?;
        let index_pages = catalog
            .get(table)
            .ok()
            .and_then(|definition| {
                definition
                    .indexes
                    .iter()
                    .find(|index| index.column == column)
                    .map(|index| index.pages.clone())
            })
            .unwrap_or_default();
        let removed = catalog.remove_index(table, column)?;
        if removed {
            for raw in index_pages {
                self.release_page(PageId(raw));
            }
            if self.active_tx.is_some() {
                catalog.save_pages(self)?;
            } else {
                catalog.save(self)?;
            }
        }
        Ok(removed)
    }

    /// Elimina una tabla y sus metadatos en memoria (SPEC-0207).
    ///
    /// Args:
    ///     table: Tabla a eliminar.
    ///
    /// Returns:
    ///     `Ok(true)` si se eliminó; `false` si no existía.
    ///
    /// Errors:
    ///     Errores de E/S al persistir el catálogo.
    pub fn drop_table(&mut self, table: &str) -> Result<bool, RuscaError> {
        self.ensure_writable("drop_table")?;
        self.require_write("drop_table")?;
        self.mark_mutated();
        let mut catalog = Catalog::load(self)?;
        let table_pages = catalog
            .get(table)
            .ok()
            .map(|definition| {
                let mut pages = definition.pages.clone();
                pages.extend(
                    definition
                        .indexes
                        .iter()
                        .flat_map(|index| index.pages.clone()),
                );
                pages
            })
            .unwrap_or_default();
        let removed = catalog.remove_table(table)?;
        if removed {
            for raw in table_pages {
                self.release_page(PageId(raw));
            }
            if self.active_tx.is_some() {
                catalog.save_pages(self)?;
            } else {
                catalog.save(self)?;
            }
            self.indexes.remove(table);
            self.primary.remove(table);
            self.stats.remove(table);
            self.stats_epoch.remove(table);
            self.plan_cache.clear();
            self.plan_cache_order.clear();
            let _ = self.save_stats();
        }
        Ok(removed)
    }

    /// Crea un índice secundario sobre una columna y lo construye desde el heap.
    ///
    /// Una tabla puede tener varios índices (uno por columna, SPEC-0104); se
    /// rechaza duplicar la misma columna. Confirma la operación (WAL-first)
    /// antes de retornar.
    ///
    /// Args:
    ///     table: Tabla destino.
    ///     column: Columna a indexar.
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] si la tabla no existe;
    ///     [`RuscaError::ColumnNotFound`] si la columna no existe;
    ///     [`RuscaError::InvalidConfig`] si esa columna ya está indexada.
    pub fn create_index(&mut self, table: &str, column: &str) -> Result<(), RuscaError> {
        self.mark_mutated();
        let mut catalog = Catalog::load(self)?;
        {
            let definition = catalog.get(table)?;
            definition.column_type(column)?;
            if definition.index_for(column).is_some() {
                return Err(RuscaError::InvalidConfig(format!(
                    "la tabla '{table}' ya tiene un índice en la columna '{column}' \
                     (cada columna se indexa una sola vez)"
                )));
            }
        }
        let indexed = crate::catalog::IndexDef {
            column: column.to_string(),
            pages: Vec::new(),
        };
        catalog.get_mut(table)?.indexes.push(indexed);
        crate::index::index_build(self, &mut catalog, table, column)?;
        if self.active_tx.is_some() {
            catalog.save_pages(self)
        } else {
            catalog.save(self)
        }
    }

    /// Ejecuta una sentencia RQL y devuelve las filas resultantes.
    ///
    /// Usa el snapshot más reciente (todos los commits visibles) para `SELECT`,
    /// `UPDATE` y `DELETE`. Las sentencias DML (SPEC-0043) devuelven una fila
    /// `{"affected": N}` con el número de filas insertadas/actualizadas/borradas.
    ///
    /// Args:
    ///     query: Texto RQL (`SELECT`, `INSERT`, `UPDATE` o `DELETE`).
    ///
    /// Returns:
    ///     Filas como mapas columna → escalar (`{"affected": N}` para DML).
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si el texto no parsea;
    ///     errores de esquema del ejecutor en otro caso.
    pub fn execute(&mut self, query: &str) -> Result<Vec<Row>, RuscaError> {
        if Self::is_write_statement(query) {
            self.ensure_writable("execute")?;
        }
        let snapshot = self.snapshot();
        self.execute_at(query, &snapshot)
    }

    /// Ejecuta una sentencia RQL con visibilidad "as of" un snapshot MVCC.
    ///
    /// Despacha `SELECT`/`INSERT`/`UPDATE`/`DELETE` (SPEC-0043). `EXPLAIN` no es
    /// una sentencia ejecutable y devuelve [`RuscaError::ParseError`] (se
    /// inspecciona con `parse_statement`).
    ///
    /// Args:
    ///     query: Texto RQL.
    ///     snapshot: Vista fija de visibilidad ([`Database::snapshot`]).
    ///
    /// Returns:
    ///     Filas visibles para `snapshot` (o `{"affected": N}` para DML).
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si el texto no parsea;
    ///     errores de esquema del ejecutor en otro caso.
    pub fn execute_at(&mut self, query: &str, snapshot: &Snapshot) -> Result<Vec<Row>, RuscaError> {
        let started = std::time::Instant::now();
        // RBAC (SPEC-0066): las sentencias DML requieren rol Write o superior.
        if Self::is_write_statement(query) {
            self.require_write("execute")?;
        }
        let query_vector = crate::cache::extract_knn_vector(query);
        let cache_key = match (crate::cache::query_signature(query), query_vector) {
            (Some(signature), Some(vector)) => Some((signature, vector)),
            _ => None,
        };
        // Caché semántico (SPEC-0065/0069): sirve hits solo con el modo ON.
        let rows = {
            if self.semantic_cache.enabled {
                if let Some((signature, vector)) = &cache_key {
                    if let Some(hit) = self.cache_lookup(signature, vector) {
                        hit
                    } else {
                        let rows = self.execute_dispatch(query, snapshot)?;
                        self.cache_store(signature.clone(), vector.clone(), rows.clone());
                        rows
                    }
                } else {
                    self.execute_dispatch(query, snapshot)?
                }
            } else {
                let rows = self.execute_dispatch(query, snapshot)?;
                if let Some((signature, vector)) = &cache_key {
                    self.cache_store(signature.clone(), vector.clone(), rows.clone());
                }
                rows
            }
        };
        let mut rows = rows;
        if let Some(limit) = self.max_result_rows {
            rows.truncate(limit);
        }
        let nanos = started.elapsed().as_nanos() as u64;
        self.note_execution(rows.len(), nanos);
        self.note_audit("execute", query);
        Ok(rows)
    }

    /// Ejecuta una sentencia ya parseada (AST reutilizado por prepared, SPEC-0211).
    ///
    /// Aplica un snapshot nuevo, el tope `max_result_rows` y las métricas/audit
    /// del camino `execute`, pero evita volver a parsear el SQL.
    ///
    /// Args:
    ///     statement: AST con los parámetros ya sustituidos.
    ///     query: Texto original (para auditoría).
    ///
    /// Returns:
    ///     Filas visibles (o `{"affected": N}` para DML).
    ///
    /// Errors:
    ///     Los del executor (`TableNotFound`, `ColumnNotFound`, `TypeMismatch`).
    pub(crate) fn execute_statement_prepared(
        &mut self,
        statement: Statement,
        query: &str,
    ) -> Result<Vec<Row>, RuscaError> {
        let started = std::time::Instant::now();
        let snapshot = self.snapshot();
        let mut rows = self.execute_statement(statement, &snapshot)?;
        if let Some(limit) = self.max_result_rows {
            rows.truncate(limit);
        }
        let nanos = started.elapsed().as_nanos() as u64;
        self.note_execution(rows.len(), nanos);
        self.note_audit("execute_prepared", query);
        Ok(rows)
    }

    /// Ejecuta un `SELECT` simple en streaming, sin materializar el resultado.
    ///
    /// Recorre el heap fila a fila aplicando visibilidad MVCC, `WHERE`,
    /// `OFFSET`, proyección y `LIMIT`; entrega cada fila proyectada al callback
    /// y solo retiene una fila a la vez (memoria O(1) en filas). Si el callback
    /// devuelve `Ok(false)` se corta el recorrido (parada temprana).
    ///
    /// Solo admite `SELECT` sin `JOIN`, tabla derivada, `KNN`, `TRAVERSE`,
    /// agregados/`GROUP BY`/`HAVING`, `ORDER BY`, `DISTINCT`, ventanas,
    /// expresiones ni paths; esas formas necesitan materializar y deben
    /// ejecutarse con [`Database::execute`].
    ///
    /// Args:
    ///     query: Texto RQL de un `SELECT` simple.
    ///     visit: Callback por fila; `Ok(false)` corta el recorrido.
    ///
    /// Returns:
    ///     Número de filas entregadas al callback.
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si el texto no parsea;
    ///     [`RuscaError::TypeMismatch`] si la sentencia no es un `SELECT`
    ///     simple (mensaje accionable con `execute()`);
    ///     errores de esquema/ejecución del pipeline de filas.
    ///
    /// Example:
    ///     ```no_run
    ///     # use ruscadb::{Database, RuscaError};
    ///     # fn demo(db: &mut Database) -> Result<(), RuscaError> {
    ///     let mut seen = 0usize;
    ///     db.execute_stream("SELECT * FROM t WHERE k > 0", |_row| {
    ///         seen += 1;
    ///         Ok(seen < 10)
    ///     })?;
    ///     # Ok(())
    ///     # }
    ///     ```
    pub fn execute_stream<F>(&mut self, query: &str, mut visit: F) -> Result<usize, RuscaError>
    where
        F: FnMut(&Row) -> Result<bool, RuscaError>,
    {
        let started = std::time::Instant::now();
        let statement = parse_statement(query)?;
        let Statement::Select(select) = statement else {
            return Err(RuscaError::TypeMismatch {
                message: format!(
                    "execute_stream solo admite SELECT simple; usa execute() para: {query}"
                ),
            });
        };
        Self::reject_non_streamable(&select)?;
        let snapshot = self.snapshot();
        let catalog = Catalog::load(self)?;
        let table = catalog.get(&select.from)?.clone();
        let filter = match select.filter.clone() {
            Some(filter) => Some(materialize_subqueries_ctx(
                self,
                &filter,
                &snapshot,
                &BTreeMap::new(),
            )?),
            None => None,
        };
        let limit = usize::try_from(select.limit.unwrap_or(IMPLICIT_LIMIT))
            .unwrap_or(usize::MAX)
            .min(self.max_result_rows.unwrap_or(usize::MAX));
        let budget = self.query_budget();
        let mut pending_offset = select.offset.unwrap_or(0) as usize;
        let mut delivered = 0usize;
        let mut scanned = 0u64;
        heap_for_each(self, &table, |_locator, record| {
            budget.check(scanned)?;
            scanned += 1;
            if !is_visible(&snapshot, &record) || !keeps_row(&table, filter.as_ref(), &record)? {
                return Ok(true);
            }
            if pending_offset > 0 {
                pending_offset -= 1;
                return Ok(true);
            }
            if delivered >= limit {
                return Ok(false);
            }
            let row = project_row(&table, &select.projection, &record.scalars)?;
            delivered += 1;
            visit(&row)
        })?;
        let nanos = started.elapsed().as_nanos() as u64;
        self.note_execution(delivered, nanos);
        self.note_audit("execute_stream", query);
        Ok(delivered)
    }

    /// Rechaza las formas que requieren materializar el resultado.
    ///
    /// Args:
    ///     select: Consulta analizada.
    ///
    /// Returns:
    ///     `Ok(())` si el streaming puede resolverla fila a fila.
    ///
    /// Errors:
    ///     [`RuscaError::TypeMismatch`] con la cláusula causante y la
    ///     alternativa `execute()`.
    pub(crate) fn reject_non_streamable(select: &Select) -> Result<(), RuscaError> {
        let reason = if select.from_derived.is_some() {
            Some("tabla derivada FROM (subquery)")
        } else if select.join.is_some() {
            Some("JOIN")
        } else if select.knn.is_some() {
            Some("KNN")
        } else if select.traverse.is_some() {
            Some("TRAVERSE")
        } else if has_match(select.filter.as_ref()) {
            Some("MATCH full-text")
        } else if !select.aggregates.is_empty()
            || !select.group_by.is_empty()
            || !select.having.is_empty()
        {
            Some("agregados/GROUP BY/HAVING")
        } else if select.order_by.is_some() {
            Some("ORDER BY")
        } else if select.distinct {
            Some("DISTINCT")
        } else if !select.windows.is_empty() {
            Some("ventanas")
        } else if !select.expressions.is_empty() {
            Some("expresiones proyectadas")
        } else if !select.paths.is_empty() {
            Some("paths de grafo")
        } else {
            None
        };
        match reason {
            Some(reason) => Err(RuscaError::TypeMismatch {
                message: format!("execute_stream no soporta {reason}; materializa con execute()"),
            }),
            None => Ok(()),
        }
    }

    /// Despacha la sentencia RQL (SELECT/INSERT/UPDATE/DELETE).
    ///
    /// Args:
    ///     query: Texto RQL.
    ///     snapshot: Vista fija de visibilidad.
    ///
    /// Returns:
    ///     Filas visibles (o `{"affected": N}` para DML).
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si el texto no parsea.
    fn execute_dispatch(
        &mut self,
        query: &str,
        snapshot: &Snapshot,
    ) -> Result<Vec<Row>, RuscaError> {
        let statement = parse_statement(query)?;
        // SPEC-0203: plan cache para SELECT simples (sin tabla derivada).
        if let Statement::Select(select) = &statement
            && select.from_derived.is_none()
        {
            if let Some(plan) = self.plan_cache_get(query) {
                return crate::executor::execute_select_with_plan(self, select, plan, snapshot);
            }
            let catalog = Catalog::load(self)?;
            let stats = self.stats(&select.from);
            if let Ok(plan) = plan_for(select, &catalog, stats) {
                self.plan_cache_store(query, plan.clone());
                return crate::executor::execute_select_with_plan(self, select, plan, snapshot);
            }
        }
        self.execute_statement(statement, snapshot)
    }

    /// Consulta la caché de planes y actualiza el LRU/contadores.
    fn plan_cache_get(&mut self, query: &str) -> Option<crate::executor::Plan> {
        let fresh = self
            .plan_cache
            .get(query)
            .is_some_and(|entry| entry.epoch == self.mutation_epoch);
        if !fresh {
            self.plan_cache.remove(query);
            self.plan_cache_order.retain(|key| key != query);
            self.plan_cache_misses = self.plan_cache_misses.wrapping_add(1);
            return None;
        }
        let plan = self.plan_cache.get(query)?.plan.clone();
        self.plan_cache_order.retain(|key| key != query);
        self.plan_cache_order.push_back(query.to_string());
        self.plan_cache_hits = self.plan_cache_hits.wrapping_add(1);
        Some(plan)
    }

    /// Inserta un plan y evicta el LRU si hace falta.
    fn plan_cache_store(&mut self, query: &str, plan: crate::executor::Plan) {
        while self.plan_cache.len() >= crate::database::PLAN_CACHE_CAPACITY {
            let Some(oldest) = self.plan_cache_order.pop_front() else {
                break;
            };
            self.plan_cache.remove(&oldest);
        }
        self.plan_cache_order.retain(|key| key != query);
        self.plan_cache_order.push_back(query.to_string());
        self.plan_cache.insert(
            query.to_string(),
            crate::database::CachedPlan {
                plan,
                epoch: self.mutation_epoch,
            },
        );
    }

    /// `(hits, misses, entradas)` de la caché de planes (SPEC-0203).
    pub fn plan_cache_stats(&self) -> (u64, u64, usize) {
        (
            self.plan_cache_hits,
            self.plan_cache_misses,
            self.plan_cache.len(),
        )
    }

    /// Ejecuta una sentencia ya parseada (incluye set ops recursivas).
    fn execute_statement(
        &mut self,
        statement: Statement,
        snapshot: &Snapshot,
    ) -> Result<Vec<Row>, RuscaError> {
        self.execute_statement_with(statement, snapshot, &mut BTreeMap::new(), &BTreeMap::new())
    }

    /// Ejecuta una sentencia con variables de sesión y CTEs visibles.
    ///
    /// Args:
    ///     statement: Sentencia analizada.
    ///     snapshot: Vista fija de visibilidad MVCC.
    ///     vars: Variables `LET` (`nombre` sin `$`) acumuladas en el script.
    ///     ctes: CTEs ya materializados, visibles por nombre.
    ///
    /// Returns:
    ///     Filas del resultado (`{"value": ...}` para `LET`/`RETURN`).
    ///
    /// Errors:
    ///     Los del executor o un error accionable para variables no definidas.
    fn execute_statement_with(
        &mut self,
        statement: Statement,
        snapshot: &Snapshot,
        vars: &mut BTreeMap<String, ScalarValue>,
        ctes: &BTreeMap<String, VirtualTable>,
    ) -> Result<Vec<Row>, RuscaError> {
        match statement {
            Statement::Select(select) => {
                let select = substitute_select_vars(&select, vars)?;
                execute_select_at_ctx(self, &select, snapshot, ctes)
            }
            Statement::Insert(insert) => self.execute_insert(&insert),
            Statement::Update(update) => self.execute_update(&update, snapshot),
            Statement::Delete(delete) => self.execute_delete(&delete, snapshot),
            Statement::SetOp {
                left,
                op,
                right,
                all,
            } => {
                let left_rows = self.execute_statement_with(*left, snapshot, vars, ctes)?;
                let right_rows = self.execute_statement_with(*right, snapshot, vars, ctes)?;
                let right_keys: BTreeSet<Vec<u8>> =
                    right_rows.iter().map(crate::executor::row_key).collect();
                let mut rows = match op {
                    SetOpKind::Union => {
                        let mut rows = left_rows;
                        rows.extend(right_rows);
                        if !all {
                            crate::executor::dedup_rows(&mut rows);
                        }
                        rows
                    }
                    SetOpKind::Intersect => {
                        let mut rows: Vec<Row> = left_rows
                            .into_iter()
                            .filter(|row| right_keys.contains(&crate::executor::row_key(row)))
                            .collect();
                        if !all {
                            crate::executor::dedup_rows(&mut rows);
                        }
                        rows
                    }
                    SetOpKind::Except => {
                        let mut rows: Vec<Row> = left_rows
                            .into_iter()
                            .filter(|row| !right_keys.contains(&crate::executor::row_key(row)))
                            .collect();
                        if !all {
                            crate::executor::dedup_rows(&mut rows);
                        }
                        rows
                    }
                };
                rows.shrink_to_fit();
                Ok(rows)
            }
            Statement::With {
                ctes: declarations,
                body,
            } => {
                let mut scope = ctes.clone();
                for cte in declarations {
                    let table = self.materialize_cte(&cte, snapshot, vars, &scope)?;
                    scope.insert(cte.name.clone(), table);
                }
                self.execute_statement_with(*body, snapshot, vars, &scope)
            }
            Statement::Relate {
                from,
                edge,
                to,
                payload,
                ts_unix,
                conflict,
            } => self.execute_relate(&from, &edge, &to, payload.as_deref(), ts_unix, &conflict),
            Statement::Let { name, expr } => {
                let expr = substitute_expr_vars(&expr, vars)?;
                let value = crate::executor::eval_scalar(&expr, &ScalarMap::new())?;
                vars.insert(name, value.clone());
                Ok(vec![Row::from([("value".to_string(), value)])])
            }
            Statement::Return(expr) => {
                let expr = substitute_expr_vars(&expr, vars)?;
                let value = crate::executor::eval_scalar(&expr, &ScalarMap::new())?;
                Ok(vec![Row::from([("value".to_string(), value)])])
            }
            Statement::Analyze { table } => {
                self.analyze(&table)?;
                Ok(Vec::new())
            }
            Statement::DropIndex { table, column } => {
                self.drop_index(&table, &column)?;
                Ok(Vec::new())
            }
            Statement::DropTable { table } => {
                self.drop_table(&table)?;
                Ok(Vec::new())
            }
            Statement::Explain(_) => Err(RuscaError::ParseError {
                message:
                    "EXPLAIN no es una sentencia ejecutable; inspecciónala con parse_statement"
                        .to_string(),
                position: 0,
            }),
        }
    }

    /// Materializa un CTE (no recursivo o recursivo) en una tabla virtual.
    ///
    /// Args:
    ///     cte: Declaración `WITH ... AS (...)`.
    ///     snapshot: Vista fija de visibilidad MVCC.
    ///     vars: Variables de sesión.
    ///     scope: CTEs visibles antes de este.
    ///
    /// Returns:
    ///     La tabla virtual con el resultado del CTE.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el CTE recursivo no tiene la forma
    ///     `<base> UNION [ALL] <recursivo>` o si declara columnas explícitas
    ///     (fuera de alcance).
    fn materialize_cte(
        &mut self,
        cte: &Cte,
        snapshot: &Snapshot,
        vars: &mut BTreeMap<String, ScalarValue>,
        scope: &BTreeMap<String, VirtualTable>,
    ) -> Result<VirtualTable, RuscaError> {
        if !cte.columns.is_empty() {
            return Err(RuscaError::InvalidConfig(
                "la lista explícita de columnas del CTE está fuera de alcance; aliasa las columnas en el SELECT interno"
                    .to_string(),
            ));
        }
        if !cte.recursive {
            let rows = self.execute_statement_with((*cte.query).clone(), snapshot, vars, scope)?;
            return Ok(VirtualTable::infer_from_rows(rows));
        }
        let Statement::SetOp {
            left,
            op,
            right,
            all,
        } = &*cte.query
        else {
            return Err(RuscaError::InvalidConfig(
                "WITH RECURSIVE exige la forma '<base> UNION [ALL] <término recursivo>'"
                    .to_string(),
            ));
        };
        if *op != SetOpKind::Union {
            return Err(RuscaError::InvalidConfig(
                "WITH RECURSIVE solo admite UNION o UNION ALL".to_string(),
            ));
        }
        let base = self.execute_statement_with((**left).clone(), snapshot, vars, scope)?;
        let mut rows = base.clone();
        let mut delta = base;
        let mut seen: BTreeSet<Vec<u8>> = rows.iter().map(crate::executor::row_key).collect();
        let mut local = scope.clone();
        local.insert(
            cte.name.clone(),
            VirtualTable::infer_from_rows(delta.clone()),
        );
        const MAX_ITERATIONS: usize = 1000;
        for _ in 0..MAX_ITERATIONS {
            if delta.is_empty() {
                break;
            }
            let step = self.execute_statement_with((**right).clone(), snapshot, vars, &local)?;
            let mut fresh = Vec::new();
            for row in step {
                if *all || seen.insert(crate::executor::row_key(&row)) {
                    fresh.push(row);
                }
            }
            if fresh.is_empty() {
                break;
            }
            rows.extend(fresh.clone());
            delta = fresh;
            local.insert(
                cte.name.clone(),
                VirtualTable::infer_from_rows(delta.clone()),
            );
        }
        Ok(VirtualTable::infer_from_rows(rows))
    }

    /// Ejecuta `RELATE tabla:id->etiqueta->tabla:id`.
    ///
    /// Returns:
    ///     `{"affected": 1}` si creó la arista, `{"affected": 0}` si ya existía.
    fn execute_relate(
        &mut self,
        from: &RecordRef,
        edge: &str,
        to: &RecordRef,
        payload: Option<&str>,
        ts_unix: Option<i64>,
        conflict: &RelateConflict,
    ) -> Result<Vec<Row>, RuscaError> {
        let changed = self.relate_with_meta(
            &from.table,
            &from.id,
            edge,
            &to.table,
            &to.id,
            payload,
            ts_unix,
            conflict,
        )?;
        Ok(vec![Row::from([(
            "affected".to_string(),
            ScalarValue::Int(i64::from(changed)),
        )])])
    }

    /// Ejecuta un script RQL (`LET ...; SELECT ...; RETURN ...`) con un
    /// contexto de variables aislado por llamada (SPEC-0186).
    ///
    /// Args:
    ///     script: Una o más sentencias separadas por `;`.
    ///
    /// Returns:
    ///     Las filas de la última sentencia ejecutada.
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si el script no parsea;
    ///     los del executor en otro caso.
    pub fn execute_script(&mut self, script: &str) -> Result<Vec<Row>, RuscaError> {
        if Self::is_write_statement(script) {
            self.ensure_writable("execute_script")?;
        }
        let snapshot = self.snapshot();
        let statements = parse_script(script)?;
        let mut vars = BTreeMap::new();
        let mut rows = Vec::new();
        for statement in statements {
            if is_write_statement(&statement) {
                self.require_write("execute_script")?;
            }
            rows =
                self.execute_statement_with(statement, &snapshot, &mut vars, &BTreeMap::new())?;
        }
        Ok(rows)
    }

    /// Crea (idempotentemente) una arista etiquetada entre dos registros.
    ///
    /// Actualiza `edges.out` del origen y `edges.incoming` del destino en una
    /// sola transacción (auto-commit o la activa). Si la arista ya existe no
    /// escribe nada.
    ///
    /// Args:
    ///     from_table: Tabla del registro origen.
    ///     from_id: ULID del origen.
    ///     label: Etiqueta de la arista.
    ///     to_table: Tabla del registro destino.
    ///     to_id: ULID del destino.
    ///
    /// Returns:
    ///     `Ok(true)` si creó la arista; `Ok(false)` si ya existía.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidId`] si un id no es un ULID o no existe;
    ///     [`RuscaError::TableNotFound`] si una tabla no existe;
    ///     [`RuscaError::InvalidConfig`] si la etiqueta está vacía.
    pub fn relate(
        &mut self,
        from_table: &str,
        from_id: &str,
        label: &str,
        to_table: &str,
        to_id: &str,
    ) -> Result<bool, RuscaError> {
        self.relate_with_meta(
            from_table,
            from_id,
            label,
            to_table,
            to_id,
            None,
            None,
            &RelateConflict::Default,
        )
    }

    /// Crea/actualiza una arista con payload y `ts_unix` (SPEC-0193).
    ///
    /// Args:
    ///     from_table: Tabla del nodo origen.
    ///     from_id: ULID del origen.
    ///     label: Etiqueta de la arista.
    ///     to_table: Tabla del nodo destino.
    ///     to_id: ULID del destino.
    ///     payload_raw: JSON crudo de `SET { ... }`; `None` = sin payload explícito.
    ///     ts_unix: `ts_unix` explícito (`AT`); `None` = ahora.
    ///     conflict: Política `ON CONFLICT`.
    ///
    /// Returns:
    ///     `Ok(true)` si creó o actualizó algo; `Ok(false)` si fue no-op.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] con prefijo `EDGE_CONFLICT` si los
    ///     metadatos difieren y la política es la default; errores de payload,
    ///     ids o catálogo en otro caso.
    #[allow(clippy::too_many_arguments)] // API interna: clave + payload/ts/política
    pub(crate) fn relate_with_meta(
        &mut self,
        from_table: &str,
        from_id: &str,
        label: &str,
        to_table: &str,
        to_id: &str,
        payload_raw: Option<&str>,
        ts_unix: Option<i64>,
        conflict: &RelateConflict,
    ) -> Result<bool, RuscaError> {
        self.ensure_writable("relate")?;
        self.require_write("relate")?;
        if label.is_empty() {
            return Err(RuscaError::InvalidConfig(
                "la etiqueta de RELATE no puede estar vacía".to_string(),
            ));
        }
        let from_id = RecordId::from_string(from_id)?;
        let to_id = RecordId::from_string(to_id)?;
        let payload_explicit = payload_raw.is_some();
        let (payload_value, payload_canonical) = parse_payload(payload_raw.unwrap_or("{}"))?;
        let ts_explicit = ts_unix.is_some();
        let ts = ts_unix.unwrap_or_else(now_unix);
        self.ensure_edge_meta_table()?;
        let mut catalog = Catalog::load(self)?;
        let from_def = catalog.get(from_table)?.clone();
        let to_def = catalog.get(to_table)?.clone();
        let meta_table = catalog.get(EDGE_META_TABLE)?.clone();
        let Some((from_locator, from_record)) =
            crate::delete::locate_row(self, &from_def, &from_id)?
        else {
            return Err(RuscaError::InvalidId(format!(
                "no existe el registro {from_table}:{from_id}"
            )));
        };
        let Some((to_locator, to_record)) = crate::delete::locate_row(self, &to_def, &to_id)?
        else {
            return Err(RuscaError::InvalidId(format!(
                "no existe el registro {to_table}:{to_id}"
            )));
        };
        let edge_exists = from_record
            .edges
            .out
            .iter()
            .any(|edge| edge.label == label && edge.node == to_id);
        let key = edge_key(from_table, &from_id, label, to_table, &to_id);
        let snapshot = self.snapshot();
        let existing = lookup_edge_meta(self, &meta_table, &key, &snapshot)?;
        let mut meta_insert: Option<Record> = None;
        let mut meta_update: Option<(crate::heap::RowLocator, Record, String)> = None;
        if let Some((locator, record, meta)) = existing {
            let payload_differs = payload_explicit && meta.payload != payload_value;
            let ts_differs = ts_explicit && meta.ts_unix != ts;
            match conflict {
                RelateConflict::DoNothing => {}
                RelateConflict::Default if payload_differs || ts_differs => {
                    return Err(RuscaError::InvalidConfig(format!(
                        "EDGE_CONFLICT: la arista {from_table}:{from_id}->{label}->{to_table}:{to_id} ya existe con payload/ts_unix distintos; usa ON CONFLICT DO NOTHING o DO UPDATE SET payload"
                    )));
                }
                RelateConflict::Default => {}
                RelateConflict::DoUpdate {
                    payload: new_payload,
                } => {
                    if ts_explicit {
                        return Err(RuscaError::InvalidConfig(
                            "EDGE_CONFLICT: ts_unix es inmutable; AT solo se admite al crear la arista"
                                .to_string(),
                        ));
                    }
                    let new_value = match new_payload {
                        Some(raw) => parse_payload(raw)?.0,
                        None => payload_value.clone(),
                    };
                    if new_value != meta.payload {
                        let canonical = serde_json::to_string(&new_value).map_err(|error| {
                            RuscaError::InvalidConfig(format!(
                                "no se pudo serializar el payload de arista: {error}"
                            ))
                        })?;
                        meta_update = Some((locator, record, canonical));
                    }
                }
            }
        } else {
            let scalars = edge_meta_scalars(
                &key,
                from_table,
                &from_id,
                label,
                to_table,
                &to_id,
                &payload_canonical,
                ts,
            );
            meta_insert = Some(Record {
                id: RecordId::new(),
                scalars,
                doc: None,
                edges: EdgeSet::default(),
                vector: None,
                blob: None,
                meta: RecordMeta::default(),
            });
        }
        if edge_exists && meta_insert.is_none() && meta_update.is_none() {
            return Ok(false);
        }
        let (tx, is_auto_commit) = match self.active_tx {
            Some(tx) => (tx, false),
            None => (self.txn.begin(), true),
        };
        let result = (|| -> Result<(), RuscaError> {
            if let Some(mut record) = meta_insert {
                let definition = catalog.get(EDGE_META_TABLE)?.clone();
                record.meta.created_tx = tx;
                record.meta.lsn = self.wal.next_lsn();
                record.scalars = validate_scalars(&definition, EDGE_META_TABLE, record.scalars)?;
                let locator = heap_insert(self, &mut catalog, EDGE_META_TABLE, &record)?;
                self.primary_insert(EDGE_META_TABLE, record.id, locator)?;
                maintain_index(self, &mut catalog, EDGE_META_TABLE, &record, locator)?;
                let entry = self.indexes.entry(EDGE_META_TABLE.to_string()).or_default();
                entry.index_record(&record, &definition)?;
                entry.finalize();
            }
            if let Some((locator, record, canonical)) = meta_update {
                let mut updated = record.clone();
                updated
                    .scalars
                    .insert("payload".to_string(), ScalarValue::Text(canonical));
                updated.meta.created_tx = tx;
                updated.meta.deleted_tx = None;
                updated.meta.lsn = self.wal.next_lsn();
                crate::dml::persist_row_update(
                    self,
                    &mut catalog,
                    &meta_table,
                    &record,
                    &updated,
                    locator,
                )?;
            }
            if !edge_exists {
                let mut updated_from = from_record.clone();
                updated_from.edges.out.push(Edge {
                    label: label.to_string(),
                    node: to_id,
                });
                updated_from.meta.created_tx = tx;
                updated_from.meta.deleted_tx = None;
                updated_from.meta.lsn = self.wal.next_lsn();
                if from_table == to_table && from_id == to_id {
                    updated_from.edges.incoming.push(Edge {
                        label: label.to_string(),
                        node: from_id,
                    });
                    crate::dml::persist_row_update(
                        self,
                        &mut catalog,
                        &from_def,
                        &from_record,
                        &updated_from,
                        from_locator,
                    )?;
                } else {
                    let mut updated_to = to_record.clone();
                    updated_to.edges.incoming.push(Edge {
                        label: label.to_string(),
                        node: from_id,
                    });
                    updated_to.meta.created_tx = tx;
                    updated_to.meta.deleted_tx = None;
                    updated_to.meta.lsn = self.wal.next_lsn();
                    crate::dml::persist_row_update(
                        self,
                        &mut catalog,
                        &from_def,
                        &from_record,
                        &updated_from,
                        from_locator,
                    )?;
                    crate::dml::persist_row_update(
                        self,
                        &mut catalog,
                        &to_def,
                        &to_record,
                        &updated_to,
                        to_locator,
                    )?;
                }
            }
            catalog.save_pages(self)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                if is_auto_commit {
                    self.commit()?;
                    self.txn.commit(tx)?;
                }
                self.note_audit("relate", label);
                self.invalidate_semantic_cache();
                Ok(true)
            }
            Err(error) => {
                if is_auto_commit {
                    self.txn.rollback(tx)?;
                }
                Err(error)
            }
        }
    }

    /// Carga el catálogo actual (instantánea para planificar e inspeccionar).
    ///
    /// Returns:
    ///     El catálogo persistido (vacío si la base es nueva).
    pub fn catalog(&mut self) -> Result<Catalog, RuscaError> {
        Catalog::load(self)
    }

    /// Explica el plan de un `EXPLAIN SELECT ...` sin ejecutarlo (SPEC-0054).
    ///
    /// Renderiza el plan de acceso ([`Plan`]) más las cláusulas presentes y,
    /// si el plan es `FullScan` sobre una tabla con filas estimadas >=
    /// [`FULL_SCAN_WARN_THRESHOLD`](ruscadb_query::limits::FULL_SCAN_WARN_THRESHOLD),
    /// añade un aviso `WARNING full-scan` (R9). No ejecuta el pipeline: solo
    /// cuenta filas para el estimado.
    ///
    /// Args:
    ///     query: Texto RQL que debe empezar por `EXPLAIN`.
    ///
    /// Returns:
    ///     Líneas del plan (`FullScan(t)`, `WHERE ...`, `LIMIT ...`, avisos).
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si no es un `EXPLAIN SELECT`;
    ///     [`RuscaError::TableNotFound`] si la tabla no existe.
    pub fn explain(&mut self, query: &str) -> Result<Vec<String>, RuscaError> {
        let inner = match parse_statement(query)? {
            Statement::Explain(explain) => explain.inner,
            Statement::Select(_) => {
                return Err(RuscaError::ParseError {
                    message: "se esperaba EXPLAIN SELECT ...".to_string(),
                    position: 0,
                });
            }
            Statement::Insert(_)
            | Statement::Update(_)
            | Statement::Delete(_)
            | Statement::Analyze { .. }
            | Statement::DropIndex { .. }
            | Statement::DropTable { .. }
            | Statement::SetOp { .. }
            | Statement::With { .. }
            | Statement::Relate { .. }
            | Statement::Let { .. }
            | Statement::Return(_) => {
                return Err(RuscaError::ParseError {
                    message: "EXPLAIN solo admite SELECT".to_string(),
                    position: 0,
                });
            }
        };
        let catalog = Catalog::load(self)?;
        let table = catalog.get(&inner.from)?.clone();
        let stats = self.stats(&inner.from).cloned();
        let plan = plan_for(&inner, &catalog, stats.as_ref())?;
        let mut lines = vec![render_plan(&plan, &inner.from)];
        if inner.filter.is_some() {
            lines.push("WHERE <predicados>".to_string());
        }
        if let Some(limit) = inner.limit {
            lines.push(format!("LIMIT {limit}"));
        }
        let estimated = match stats.as_ref() {
            Some(stats) => (stats.rows as f64 * filter_selectivity(&inner, stats)).round() as u64,
            None => heap_scan(self, &table)?.len() as u64,
        };
        let selectivity = stats
            .as_ref()
            .map(|stats| filter_selectivity(&inner, stats))
            .unwrap_or(1.0);
        lines.push(format!("ESTIMATED_ROWS {estimated}"));
        lines.push(format!(
            "COST {:.2}",
            scan_cost(&plan, estimated as f64, selectivity)
        ));
        lines.push(format!("STRATEGY {}", strategy_name(&plan)));
        lines.push(format!(
            "STATS {}",
            if stats.is_some() { "fresh" } else { "absent" }
        ));
        if matches!(plan, Plan::FullScan)
            && let Some(warning) = full_scan_warning(&plan, estimated)
        {
            lines.push(warning);
        }
        if let Some(join) = &inner.join {
            let (strategy, estimated) = crate::join::join_strategy_for(self, &inner, join)?;
            lines.push(format!("JOIN {}", join.table));
            lines.push(format!("JOIN_ESTIMATED_ROWS {estimated}"));
            lines.push(format!("STRATEGY {}", strategy.as_str()));
        }
        Ok(lines)
    }

    /// Ejecuta `EXPLAIN ANALYZE`: plan + filas/tiempo reales (SPEC-0204).
    ///
    /// Args:
    ///     query: Texto `EXPLAIN <select>`.
    ///
    /// Returns:
    ///     Líneas del plan más `ACTUAL_ROWS` y `ACTUAL_TIME_MS`.
    ///
    /// Errors:
    ///     Las de [`Self::explain`] o las de la ejecución del `SELECT`.
    pub fn explain_analyze(&mut self, query: &str) -> Result<Vec<String>, RuscaError> {
        let mut lines = self.explain(query)?;
        let sql = query
            .trim_start()
            .split_once(char::is_whitespace)
            .map(|(_, rest)| rest.trim_start())
            .unwrap_or_default();
        let started = std::time::Instant::now();
        let rows = self.execute(sql)?;
        let elapsed = started.elapsed();
        lines.push(format!("ACTUAL_ROWS {}", rows.len()));
        lines.push(format!(
            "ACTUAL_TIME_MS {:.3}",
            elapsed.as_secs_f64() * 1000.0
        ));
        Ok(lines)
    }

    /// Ejecuta una consulta en un snapshot historico (time travel, SPEC-0129).
    /// Args:
    ///     query: Consulta RQL.
    ///     snapshot_tx_id: TxId (LSN) del snapshot; 0 = snapshot actual.
    /// Returns:
    ///     Filas visibles en ese snapshot.
    pub fn execute_at_lsn(
        &mut self,
        query: &str,
        snapshot_tx_id: u64,
    ) -> Result<Vec<crate::Row>, RuscaError> {
        let snapshot = self.snapshot_at(snapshot_tx_id);
        self.execute_at(query, &snapshot)
    }

    /// Construye un snapshot publico para `tx_id` (0 = snapshot actual).
    ///
    /// Args:
    ///     tx_id: Transaccion (0 = actual).
    ///
    /// Returns:
    ///     Snapshot listo para [`Self::execute_at`].
    pub fn snapshot_at(&self, tx_id: u64) -> Snapshot {
        if tx_id == 0 {
            self.snapshot()
        } else {
            Snapshot::at(tx_id)
        }
    }

    /// Transaccion del snapshot actual (ultima asignada).
    ///
    /// Returns:
    ///     `TxId` visible para `replay --as-of`.
    pub fn current_tx(&self) -> u64 {
        self.snapshot().tx_id
    }

    /// Alias de [`Self::execute_at_lsn`] para `replay --as-of <tx_id>`.
    ///
    /// Args:
    ///     query: Consulta RQL.
    ///     tx_id: Transaccion historica (0 = actual).
    ///
    /// Returns:
    ///     Filas visibles en ese snapshot.
    ///
    /// Errors:
    ///     Los mismos que [`Self::execute_at`].
    pub fn replay_as_of(&mut self, query: &str, tx_id: u64) -> Result<Vec<crate::Row>, RuscaError> {
        self.execute_at_lsn(query, tx_id)
    }
}

/// Renderiza una línea de plan (`FullScan(t)`, `IndexScan(t.col)`, ...).
fn render_plan(plan: &Plan, table: &str) -> String {
    match plan {
        Plan::FullScan => format!("FullScan({table})"),
        Plan::IndexScan { column } => format!("IndexScan({table}.{column})"),
        Plan::KnnScan { column } => format!("KnnScan({table}.{column})"),
        Plan::TraverseScan { column } => format!("TraverseScan({table}.{column})"),
    }
}

/// Aplica la allowlist de modelos: valida el vector y fija su versión (SI-2).
///
/// No-op si el registro no trae `vector` o si la allowlist está vacía.
///
/// Args:
///     database: Base cuyo registro de modelos se consulta.
///     record: Registro a validar y enriquecer in situ.
///
/// Errors:
///     [`RuscaError::InvalidConfig`] si el vector no cumple la allowlist.
pub(crate) fn apply_registry(database: &Database, record: &mut Record) -> Result<(), RuscaError> {
    let Some(vector) = record.vector.as_ref() else {
        return Ok(());
    };
    database.registry.validate(vector)?;
    if let Some(version) = database.registry.version_of(&vector.meta.model_id) {
        record.meta.embedding_version = Some(version);
    }
    Ok(())
}

/// Valida el nombre y las columnas de una tabla nueva.
fn validate_schema(name: &str, columns: &[ColumnDef]) -> Result<(), RuscaError> {
    if name.is_empty() {
        return Err(RuscaError::InvalidConfig(
            "el nombre de la tabla no puede estar vacío".to_string(),
        ));
    }
    if columns.is_empty() {
        return Err(RuscaError::InvalidConfig(format!(
            "la tabla '{name}' debe tener al menos una columna"
        )));
    }
    let mut seen: Vec<&str> = Vec::with_capacity(columns.len());
    for column in columns {
        if column.name.is_empty() {
            return Err(RuscaError::InvalidConfig(format!(
                "la tabla '{name}' tiene una columna sin nombre"
            )));
        }
        if seen.contains(&column.name.as_str()) {
            return Err(RuscaError::InvalidConfig(format!(
                "la columna '{}' está duplicada en la tabla '{name}'",
                column.name
            )));
        }
        seen.push(&column.name);
    }
    Ok(())
}

/// Valida los escalares contra el esquema (con coerción `Int→Float`).
pub(crate) fn validate_scalars(
    definition: &TableDef,
    table: &str,
    scalars: ScalarMap,
) -> Result<ScalarMap, RuscaError> {
    for key in scalars.keys() {
        if definition.column_type(key).is_err() {
            return Err(RuscaError::ColumnNotFound {
                column: key.clone(),
            });
        }
    }
    let mut validated = ScalarMap::new();
    for column in &definition.columns {
        let value = scalars
            .get(&column.name)
            .ok_or_else(|| RuscaError::ColumnNotFound {
                column: column.name.clone(),
            })?;
        validated.insert(
            column.name.clone(),
            coerce_value(table, &column.name, column.col_type, value)?,
        );
    }
    Ok(validated)
}

/// Ajusta un valor al tipo de su columna o falla con `TypeMismatch`.
fn coerce_value(
    table: &str,
    column: &str,
    expected: ColumnType,
    value: &ScalarValue,
) -> Result<ScalarValue, RuscaError> {
    match (expected, value) {
        (_, ScalarValue::Null) => Ok(ScalarValue::Null),
        (ColumnType::Bool, ScalarValue::Bool(_))
        | (ColumnType::Int, ScalarValue::Int(_))
        | (ColumnType::Float, ScalarValue::Float(_))
        | (ColumnType::Text, ScalarValue::Text(_)) => Ok(value.clone()),
        (ColumnType::Float, ScalarValue::Int(number)) => Ok(ScalarValue::Float(*number as f64)),
        _ => Err(RuscaError::TypeMismatch {
            message: format!(
                "la columna '{column}' de '{table}' es {expected:?} pero recibió {value:?} (ajusta el valor al esquema)"
            ),
        }),
    }
}

/// Actualiza todos los índices de la tabla con la fila recién insertada.
///
/// Args:
///     database: Base abierta.
///     catalog: Catálogo (asignador *bump* + definición de la tabla).
///     table: Tabla dueña de los índices.
///     record: Registro insertado.
///     locator: Localizador de la fila.
///
/// Errors:
///     [`RuscaError::TableNotFound`] / [`RuscaError::TypeMismatch`] si el valor
///     no pertenece a una columna indexada.
pub(crate) fn maintain_index(
    database: &mut Database,
    catalog: &mut Catalog,
    table: &str,
    record: &Record,
    locator: crate::heap::RowLocator,
) -> Result<(), RuscaError> {
    // SPEC-0104: la tabla puede tener varios índices; se mantiene cada uno.
    let columns = catalog.get(table)?.index_columns();
    for column in columns {
        let value = record
            .scalars
            .get(&column)
            .cloned()
            .unwrap_or(ScalarValue::Null);
        index_insert(database, catalog, table, &column, &value, locator)?;
    }
    Ok(())
}

/// Timestamp Unix actual en segundos (0 si el reloj es anterior a epoch).
fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

/// Indica si una sentencia escribe datos (para RBAC y `ensure_writable`).
fn is_write_statement(statement: &Statement) -> bool {
    match statement {
        Statement::Insert(_)
        | Statement::Update(_)
        | Statement::Delete(_)
        | Statement::Analyze { .. }
        | Statement::DropIndex { .. }
        | Statement::DropTable { .. }
        | Statement::Relate { .. } => true,
        Statement::SetOp { left, right, .. } => {
            is_write_statement(left) || is_write_statement(right)
        }
        Statement::With { ctes, body } => {
            ctes.iter().any(|cte| is_write_statement(&cte.query)) || is_write_statement(body)
        }
        Statement::Select(_)
        | Statement::Explain(_)
        | Statement::Let { .. }
        | Statement::Return(_) => false,
    }
}

/// Sustituye variables `$nombre` por sus valores en una expresión.
///
/// Args:
///     expression: Expresión del IR.
///     vars: Variables de sesión (`nombre` sin `$`).
///
/// Returns:
///     La expresión con las variables ya resueltas.
///
/// Errors:
///     [`RuscaError::InvalidConfig`] si una variable no está definida.
fn substitute_expr_vars(
    expression: &Expr,
    vars: &BTreeMap<String, ScalarValue>,
) -> Result<Expr, RuscaError> {
    Ok(match expression {
        Expr::Column(name) if name.starts_with('$') => {
            let variable = &name[1..];
            let value = vars.get(variable).ok_or_else(|| {
                RuscaError::InvalidConfig(format!(
                    "variable de sesión no definida: '${variable}' (defínela con LET antes de usarla)"
                ))
            })?;
            crate::executor::scalar_expr(value)
        }
        Expr::Case {
            operand,
            branches,
            otherwise,
        } => Expr::Case {
            operand: match operand {
                Some(operand) => Some(Box::new(substitute_expr_vars(operand, vars)?)),
                None => None,
            },
            branches: branches
                .iter()
                .map(|(condition, result)| {
                    Ok((
                        substitute_expr_vars(condition, vars)?,
                        substitute_expr_vars(result, vars)?,
                    ))
                })
                .collect::<Result<_, RuscaError>>()?,
            otherwise: match otherwise {
                Some(otherwise) => Some(Box::new(substitute_expr_vars(otherwise, vars)?)),
                None => None,
            },
        },
        Expr::Compare { left, op, right } => Expr::Compare {
            left: Box::new(substitute_expr_vars(left, vars)?),
            op: *op,
            right: Box::new(substitute_expr_vars(right, vars)?),
        },
        Expr::And(left, right) => Expr::And(
            Box::new(substitute_expr_vars(left, vars)?),
            Box::new(substitute_expr_vars(right, vars)?),
        ),
        Expr::Or(left, right) => Expr::Or(
            Box::new(substitute_expr_vars(left, vars)?),
            Box::new(substitute_expr_vars(right, vars)?),
        ),
        Expr::Not(inner) => Expr::Not(Box::new(substitute_expr_vars(inner, vars)?)),
        Expr::IsNull { expr, negated } => Expr::IsNull {
            expr: Box::new(substitute_expr_vars(expr, vars)?),
            negated: *negated,
        },
        Expr::InList {
            expr,
            list,
            negated,
        } => Expr::InList {
            expr: Box::new(substitute_expr_vars(expr, vars)?),
            list: list
                .iter()
                .map(|item| substitute_expr_vars(item, vars))
                .collect::<Result<_, _>>()?,
            negated: *negated,
        },
        Expr::InSubquery {
            expr,
            query,
            negated,
        } => Expr::InSubquery {
            expr: Box::new(substitute_expr_vars(expr, vars)?),
            query: Box::new(substitute_select_vars(query, vars)?),
            negated: *negated,
        },
        Expr::ScalarSubquery(query) => {
            Expr::ScalarSubquery(Box::new(substitute_select_vars(query, vars)?))
        }
        Expr::Exists { query, negated } => Expr::Exists {
            query: Box::new(substitute_select_vars(query, vars)?),
            negated: *negated,
        },
        Expr::Between {
            expr,
            low,
            high,
            negated,
        } => Expr::Between {
            expr: Box::new(substitute_expr_vars(expr, vars)?),
            low: Box::new(substitute_expr_vars(low, vars)?),
            high: Box::new(substitute_expr_vars(high, vars)?),
            negated: *negated,
        },
        Expr::Like {
            expr,
            pattern,
            case_insensitive,
            negated,
        } => Expr::Like {
            expr: Box::new(substitute_expr_vars(expr, vars)?),
            pattern: Box::new(substitute_expr_vars(pattern, vars)?),
            case_insensitive: *case_insensitive,
            negated: *negated,
        },
        Expr::Coalesce(items) => Expr::Coalesce(
            items
                .iter()
                .map(|item| substitute_expr_vars(item, vars))
                .collect::<Result<_, _>>()?,
        ),
        Expr::Nullif(left, right) => Expr::Nullif(
            Box::new(substitute_expr_vars(left, vars)?),
            Box::new(substitute_expr_vars(right, vars)?),
        ),
        other => other.clone(),
    })
}

/// Sustituye variables `$nombre` en un `SELECT` completo.
///
/// Args:
///     select: Consulta analizada.
///     vars: Variables de sesión.
///
/// Returns:
///     La consulta con variables resueltas (incluidas subconsultas y tablas
///     derivadas).
///
/// Errors:
///     [`RuscaError::InvalidConfig`] si una variable no está definida.
fn substitute_select_vars(
    select: &Select,
    vars: &BTreeMap<String, ScalarValue>,
) -> Result<Select, RuscaError> {
    let mut cloned = select.clone();
    if let Some(filter) = &cloned.filter {
        cloned.filter = Some(substitute_expr_vars(filter, vars)?);
    }
    for aggregate in &mut cloned.aggregates {
        if let Some(expr) = &aggregate.expr {
            aggregate.expr = Some(substitute_expr_vars(expr, vars)?);
        }
    }
    for condition in &mut cloned.having {
        condition.literal = substitute_expr_vars(&condition.literal, vars)?;
    }
    for expression in &mut cloned.expressions {
        expression.expr = substitute_expr_vars(&expression.expr, vars)?;
    }
    if let Some(derived) = &cloned.from_derived {
        cloned.from_derived = Some(Box::new(substitute_select_vars(derived, vars)?));
    }
    Ok(cloned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::{Plan, execute_with_plan, plan_for};
    use crate::{ColumnType, Embedding, EmbeddingMeta, ScalarValue};
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;
    use ruscadb_query::{Projection, parse};

    /// Abre una base temporal de pruebas con pool amplio (sin backpressure).
    fn open_test_db(tag: &str) -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().expect("directorio temporal");
        let path = dir.path().join(format!("{tag}.db"));
        let database =
            Database::open(crate::DbConfig::new(&path, 64)).expect("apertura de la base");
        (dir, database)
    }

    /// Crea la tabla `t(a INT, b TEXT)` vacía.
    fn create_ab_table(database: &mut Database) {
        database
            .create_table(
                "t",
                vec![
                    ColumnDef {
                        name: "a".to_string(),
                        col_type: ColumnType::Int,
                    },
                    ColumnDef {
                        name: "b".to_string(),
                        col_type: ColumnType::Text,
                    },
                ],
            )
            .expect("create_table");
    }

    /// Crea `t(a INT, b TEXT)` con tres filas de ejemplo.
    fn seed_table(database: &mut Database) {
        create_ab_table(database);
        for (value, label) in [(1_i64, "x"), (2, "x"), (3, "y")] {
            let mut scalars = ScalarMap::new();
            scalars.insert("a".to_string(), ScalarValue::Int(value));
            scalars.insert("b".to_string(), ScalarValue::Text(label.to_string()));
            database.insert("t", scalars).expect("insert");
        }
    }

    /// Inserta en `t` los pares `(a, b)` dados (`a` admite `None` = `NULL`).
    fn seed_pairs(database: &mut Database, pairs: &[(Option<i64>, &str)]) {
        for (value, label) in pairs {
            let scalar = value.map_or(ScalarValue::Null, ScalarValue::Int);
            let mut scalars = ScalarMap::new();
            scalars.insert("a".to_string(), scalar);
            scalars.insert("b".to_string(), ScalarValue::Text((*label).to_string()));
            database.insert("t", scalars).expect("insert");
        }
    }

    /// Extrae la columna `a` como enteros, tratando `NULL`/ausente como `None`.
    fn column_a(rows: &[Row]) -> Vec<Option<i64>> {
        rows.iter()
            .map(|row| match row.get("a") {
                Some(ScalarValue::Null) | None => None,
                Some(ScalarValue::Int(value)) => Some(*value),
                other => panic!("se esperaba Int/NULL en 'a', se obtuvo {other:?}"),
            })
            .collect()
    }

    /// Extrae la columna `b` como textos.
    fn column_b(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row.get("b") {
                Some(ScalarValue::Text(value)) => value.clone(),
                other => panic!("se esperaba Text en 'b', se obtuvo {other:?}"),
            })
            .collect()
    }

    /// AC-0012-01 — crear → insertar 3 filas → `SELECT *` las devuelve.
    #[test]
    // @spec AC-0012-01
    fn test_ac_0012_01_create_insert_select_all() {
        let (_dir, mut database) = open_test_db("ac01");
        seed_table(&mut database);

        let rows = database.execute("SELECT * FROM t").expect("select");
        assert_eq!(rows.len(), 3);
        let first = rows[0].get("a").expect("columna a");
        assert_eq!(first, &ScalarValue::Int(1));
        assert_eq!(
            rows[0].get("b").expect("columna b"),
            &ScalarValue::Text("x".to_string())
        );
        assert_eq!(rows[2].get("a").expect("columna a"), &ScalarValue::Int(3));
    }

    /// AC-0012-02 — filtro con `AND`, proyección y `LIMIT`.
    #[test]
    // @spec AC-0012-02
    fn test_ac_0012_02_where_projection_limit() {
        let (_dir, mut database) = open_test_db("ac02");
        seed_table(&mut database);

        let rows = database
            .execute("SELECT a FROM t WHERE b = 'x' AND a > 1 LIMIT 1")
            .expect("select");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].len(), 1);
        assert_eq!(rows[0].get("a").expect("columna a"), &ScalarValue::Int(2));
    }

    /// AC-0012-03 — el plan usa el índice y coincide con el full scan.
    #[test]
    // @spec AC-0012-03
    fn test_ac_0012_03_index_scan_matches_full_scan() {
        let (_dir, mut database) = open_test_db("ac03");
        seed_table(&mut database);
        database.create_index("t", "a").expect("create_index");

        let select = parse("SELECT * FROM t WHERE a = 2").expect("parse");
        let catalog = database.catalog().expect("catálogo");
        let plan = plan_for(&select, &catalog, None).expect("plan");
        assert_eq!(
            plan,
            Plan::IndexScan {
                column: "a".to_string()
            }
        );

        let via_index = execute_with_plan(&mut database, &select, plan).expect("index scan");
        let via_full =
            execute_with_plan(&mut database, &select, Plan::FullScan).expect("full scan");
        assert_eq!(via_index, via_full);
        assert_eq!(via_index.len(), 1);
        assert_eq!(
            via_index[0].get("a").expect("columna a"),
            &ScalarValue::Int(2)
        );
    }

    /// AC-0012-04 — catálogo, filas e índice sobreviven a cerrar y reabrir.
    #[test]
    // @spec AC-0012-04
    fn test_ac_0012_04_catalog_survives_reopen() {
        let dir = tempfile::tempdir().expect("directorio temporal");
        let path = dir.path().join("reopen.db");
        {
            let mut database = Database::open(crate::DbConfig::new(&path, 64)).expect("apertura");
            seed_table(&mut database);
            database.create_index("t", "a").expect("create_index");
            database.close().expect("cierre");
        }
        let mut database = Database::open(crate::DbConfig::new(&path, 64)).expect("reapertura");
        let rows = database.execute("SELECT * FROM t").expect("select");
        assert_eq!(rows.len(), 3);
        let filtered = database
            .execute("SELECT a FROM t WHERE a = 3")
            .expect("select con índice");
        assert_eq!(filtered.len(), 1);
        assert_eq!(
            filtered[0].get("a").expect("columna a"),
            &ScalarValue::Int(3)
        );
    }

    /// AC-0012-05 — tabla inexistente y tipo incompatible dan errores accionables.
    #[test]
    // @spec AC-0012-05
    fn test_ac_0012_05_schema_errors_are_actionable() {
        let (_dir, mut database) = open_test_db("ac05");
        seed_table(&mut database);

        let missing = database
            .execute("SELECT * FROM ausente")
            .expect_err("tabla ausente");
        assert!(
            matches!(missing, RuscaError::TableNotFound { ref table } if table == "ausente"),
            "se esperaba TableNotFound, se obtuvo {missing:?}"
        );
        assert!(missing.to_string().contains("ausente"));

        let mut bad = ScalarMap::new();
        bad.insert("a".to_string(), ScalarValue::Text("no-es-int".to_string()));
        bad.insert("b".to_string(), ScalarValue::Text("x".to_string()));
        let mismatch = database.insert("t", bad).expect_err("tipo incompatible");
        assert!(
            matches!(mismatch, RuscaError::TypeMismatch { .. }),
            "se esperaba TypeMismatch, se obtuvo {mismatch:?}"
        );
        assert!(mismatch.to_string().contains('a'));

        let unknown = database
            .execute("SELECT inexistente FROM t")
            .expect_err("columna ausente");
        assert!(
            matches!(unknown, RuscaError::ColumnNotFound { ref column } if column == "inexistente"),
            "se esperaba ColumnNotFound, se obtuvo {unknown:?}"
        );
    }

    /// Construye un registro con el escalar `a="x"` y un vector de modelo dado.
    ///
    /// Args:
    ///     model_id: Identificador del modelo del vector.
    ///     values: Valores del vector.
    ///     metric: Métrica declarada.
    ///
    /// Returns:
    ///     Un [`Record`] listo para `insert_record`.
    fn record_with_vector(model_id: &str, values: Vec<f32>, metric: Metric) -> Record {
        let mut scalars = ScalarMap::new();
        scalars.insert("a".to_string(), ScalarValue::Text("x".to_string()));
        let meta = EmbeddingMeta {
            model_id: model_id.to_string(),
            dim: values.len(),
            metric,
        };
        Record {
            id: RecordId::new(),
            scalars,
            doc: None,
            edges: EdgeSet::default(),
            vector: Some(Embedding::new(values, meta).expect("embedding válido")),
            blob: None,
            meta: RecordMeta::default(),
        }
    }

    /// AC-0032-05 — la fachada aplica la allowlist en `insert_record`.
    #[test] // @spec AC-0032-05
    fn test_ac_0032_05_database_enforces_registry() {
        let (_dir, mut database) = open_test_db("ac0032_05");
        database
            .create_table(
                "t",
                vec![ColumnDef {
                    name: "a".to_string(),
                    col_type: ColumnType::Text,
                }],
            )
            .expect("create_table");
        database
            .register_model("m1", 3, Metric::Cosine, 7)
            .expect("register_model");

        let unknown = record_with_vector("m2", vec![0.1, 0.2, 0.3], Metric::Cosine);
        let error = database
            .insert_record("t", unknown)
            .expect_err("modelo ajeno debe rechazarse");
        assert!(matches!(error, RuscaError::InvalidConfig(_)));
        assert!(error.to_string().contains("m2"));
        assert_eq!(
            database.primary_index_len("t"),
            0,
            "un rechazo no debe escribir"
        );

        let bad_dim = record_with_vector("m1", vec![0.1, 0.2], Metric::Cosine);
        let dim_error = database
            .insert_record("t", bad_dim)
            .expect_err("dimensión incompatible debe rechazarse");
        assert!(matches!(dim_error, RuscaError::InvalidConfig(_)));
        assert_eq!(database.primary_index_len("t"), 0);

        let good = record_with_vector("m1", vec![0.1, 0.2, 0.3], Metric::Cosine);
        let id = database.insert_record("t", good).expect("modelo válido");
        let stored = database
            .get_record("t", &id)
            .expect("get_record")
            .expect("el registro existe");
        assert_eq!(stored.meta.embedding_version, Some(7));
    }

    proptest! {
        /// PBT de compatibilidad (NF-0032-01): con registro vacío, `insert_record`
        /// acepta cualquier vector y deja `embedding_version` sin fijar.
        #[test]
        fn prop_empty_registry_insert_accepts_any_vector(
            model_id in "[a-zA-Z0-9_-]{0,12}",
            values in prop::collection::vec(-100.0f32..100.0f32, 1..12),
            metric in prop::sample::select(vec![
                Metric::L2,
                Metric::Cosine,
                Metric::InnerProduct,
            ]),
        ) {
            let (_dir, mut database) = open_test_db("prop_registry");
            database
                .create_table(
                    "t",
                    vec![ColumnDef { name: "a".to_string(), col_type: ColumnType::Text }],
                )
                .expect("create_table");
            let record = record_with_vector(&model_id, values, metric);
            let id = database
                .insert_record("t", record)
                .expect("registro vacío debe aceptar");
            let stored = database.get_record("t", &id).expect("get_record").expect("existe");
            prop_assert_eq!(stored.meta.embedding_version, None);
        }
        #[test]
        fn prop_insert_select_roundtrip(
            inputs in prop::collection::vec((prop::num::i64::ANY, "[a-z]{1,6}"), 1..30),
        ) {
            let (_dir, mut database) = open_test_db("proptest");
            database
                .create_table(
                    "t",
                    vec![
                        ColumnDef { name: "a".to_string(), col_type: ColumnType::Int },
                        ColumnDef { name: "b".to_string(), col_type: ColumnType::Text },
                    ],
                )
                .expect("create_table");
            let mut expected: Vec<Row> = Vec::new();
            for (value, label) in &inputs {
                let mut scalars = ScalarMap::new();
                scalars.insert("a".to_string(), ScalarValue::Int(*value));
                scalars.insert("b".to_string(), ScalarValue::Text(label.clone()));
                database.insert("t", scalars).expect("insert");
                let mut row = Row::new();
                row.insert("a".to_string(), ScalarValue::Int(*value));
                row.insert("b".to_string(), ScalarValue::Text(label.clone()));
                expected.push(row);
            }
            let rows = database.execute("SELECT * FROM t").expect("select");
            prop_assert_eq!(rows.len(), expected.len());
            prop_assert_eq!(rows, expected);
        }
    }

    /// La proyección respeta el orden pedido y `*` trae todas las columnas.
    #[test]
    fn test_projection_star_returns_all_columns() {
        let (_dir, mut database) = open_test_db("proj");
        seed_table(&mut database);
        let rows = database.execute("SELECT b FROM t LIMIT 2").expect("select");
        assert_eq!(rows.len(), 2);
        for row in &rows {
            assert_eq!(row.len(), 1);
            assert!(row.contains_key("b"));
        }
        let parsed = parse("SELECT * FROM t").expect("parse");
        assert_eq!(parsed.projection, Projection::All);
    }

    /// AC-0036-02 — `ORDER BY a ASC` devuelve las filas en orden ascendente.
    #[test] // @spec AC-0036-02
    fn test_ac_0036_02_execute_order_asc() {
        let (_dir, mut database) = open_test_db("ac0036_02");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[(Some(3), "c"), (Some(1), "a"), (Some(2), "b")],
        );

        let rows = database
            .execute("SELECT a, b FROM t ORDER BY a ASC")
            .expect("select");
        assert_eq!(column_a(&rows), vec![Some(1), Some(2), Some(3)]);
        assert_eq!(column_b(&rows), vec!["a", "b", "c"]);
    }

    /// AC-0036-03 — `ORDER BY a DESC LIMIT 2` devuelve las 2 mayores (desc.).
    #[test] // @spec AC-0036-03
    fn test_ac_0036_03_execute_order_desc_limit() {
        let (_dir, mut database) = open_test_db("ac0036_03");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[(Some(1), "a"), (Some(3), "c"), (Some(2), "b")],
        );

        let rows = database
            .execute("SELECT a FROM t ORDER BY a DESC LIMIT 2")
            .expect("select");
        assert_eq!(column_a(&rows), vec![Some(3), Some(2)]);
    }

    /// AC-0036-04 — los `NULL` van al final en `ASC` y al principio en `DESC`.
    #[test] // @spec AC-0036-04
    fn test_ac_0036_04_nulls_last_asc() {
        let (_dir, mut database) = open_test_db("ac0036_04");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[
                (Some(2), "b"),
                (None, "n1"),
                (Some(1), "a"),
                (None, "n2"),
                (Some(3), "c"),
            ],
        );

        let ascending = database
            .execute("SELECT a FROM t ORDER BY a ASC")
            .expect("asc");
        assert_eq!(
            column_a(&ascending),
            vec![Some(1), Some(2), Some(3), None, None]
        );

        let descending = database
            .execute("SELECT a FROM t ORDER BY a DESC")
            .expect("desc");
        assert_eq!(
            column_a(&descending),
            vec![None, None, Some(3), Some(2), Some(1)]
        );
    }

    /// AC-0036-05 — `ORDER BY` sobre columna inexistente da `ColumnNotFound`.
    #[test] // @spec AC-0036-05
    fn test_ac_0036_05_order_by_unknown_column() {
        let (_dir, mut database) = open_test_db("ac0036_05");
        seed_table(&mut database);

        let error = database
            .execute("SELECT * FROM t ORDER BY ausente")
            .expect_err("columna ausente");
        assert!(
            matches!(error, RuscaError::ColumnNotFound { ref column } if column == "ausente"),
            "se esperaba ColumnNotFound, se obtuvo {error:?}"
        );
        assert!(error.to_string().contains("ausente"));
    }

    /// BVA — ordenar por una columna no proyectada y con valores duplicados
    /// (el orden es estable: empates conservan el orden de inserción).
    #[test]
    fn test_ac_0036_bva_unprojected_and_duplicates() {
        let (_dir, mut database) = open_test_db("ac0036_bva");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[
                (Some(2), "p"),
                (Some(1), "q"),
                (Some(2), "r"),
                (Some(1), "s"),
            ],
        );

        let rows = database
            .execute("SELECT b FROM t ORDER BY a ASC")
            .expect("select");
        assert_eq!(column_b(&rows), vec!["q", "s", "p", "r"]);
    }

    /// Localiza la fila del grupo etiquetado con `label` en la columna `b`.
    ///
    /// Args:
    ///     rows: Filas agregadas.
    ///     label: Etiqueta del grupo.
    ///
    /// Returns:
    ///     La fila del grupo.
    ///
    /// Raises:
    ///     Panic si no existe el grupo (fallo de test).
    fn group_row<'a>(rows: &'a [Row], label: &str) -> &'a Row {
        rows.iter()
            .find(|row| row.get("b") == Some(&ScalarValue::Text(label.to_string())))
            .unwrap_or_else(|| panic!("no hay grupo '{label}' en {rows:?}"))
    }

    /// Devuelve `COUNT(*)` del grupo etiquetado con `label` en `b`.
    ///
    /// Args:
    ///     rows: Filas agregadas.
    ///     label: Etiqueta del grupo.
    ///
    /// Returns:
    ///     El conteo del grupo, o `None` si no existe.
    fn group_count(rows: &[Row], label: &str) -> Option<i64> {
        rows.iter()
            .find(|row| row.get("b") == Some(&ScalarValue::Text(label.to_string())))
            .and_then(|row| match row.get("count") {
                Some(ScalarValue::Int(value)) => Some(*value),
                _ => None,
            })
    }

    /// AC-0040-02 — `COUNT(*)` agrupado cuenta las filas de cada grupo.
    #[test] // @spec AC-0040-02
    fn test_ac_0040_02_count_groups() {
        let (_dir, mut database) = open_test_db("ac0040_02");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[
                (Some(1), "x"),
                (Some(2), "x"),
                (Some(3), "y"),
                (Some(4), "z"),
            ],
        );

        let rows = database
            .execute("SELECT b, COUNT(*) FROM t GROUP BY b")
            .expect("select");
        assert_eq!(rows.len(), 3);
        assert_eq!(group_count(&rows, "x"), Some(2));
        assert_eq!(group_count(&rows, "y"), Some(1));
        assert_eq!(group_count(&rows, "z"), Some(1));
    }

    /// AC-0040-03 — `SUM`/`AVG`/`COUNT(col)` ignoran los `NULL`.
    #[test] // @spec AC-0040-03
    fn test_ac_0040_03_sum_avg_ignore_nulls() {
        let (_dir, mut database) = open_test_db("ac0040_03");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[
                (Some(1), "g"),
                (Some(2), "g"),
                (None, "g"),
                (Some(10), "h"),
                (None, "h"),
            ],
        );

        let rows = database
            .execute("SELECT b, SUM(a), AVG(a), COUNT(a) FROM t GROUP BY b")
            .expect("select");
        let group_g = group_row(&rows, "g");
        assert_eq!(group_g.get("sum_a"), Some(&ScalarValue::Int(3)));
        assert_eq!(group_g.get("avg_a"), Some(&ScalarValue::Float(1.5)));
        assert_eq!(group_g.get("count_a"), Some(&ScalarValue::Int(2)));

        let group_h = group_row(&rows, "h");
        assert_eq!(group_h.get("sum_a"), Some(&ScalarValue::Int(10)));
        assert_eq!(group_h.get("avg_a"), Some(&ScalarValue::Float(10.0)));
        assert_eq!(group_h.get("count_a"), Some(&ScalarValue::Int(1)));
    }

    /// AC-0040-04 — `MIN`/`MAX` devuelven el mínimo y máximo por grupo.
    #[test] // @spec AC-0040-04
    fn test_ac_0040_04_min_max() {
        let (_dir, mut database) = open_test_db("ac0040_04");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[
                (Some(3), "g"),
                (None, "g"),
                (Some(1), "g"),
                (Some(2), "g"),
                (Some(5), "h"),
            ],
        );

        let rows = database
            .execute("SELECT b, MIN(a), MAX(a) FROM t GROUP BY b")
            .expect("select");
        let group_g = group_row(&rows, "g");
        assert_eq!(group_g.get("min_a"), Some(&ScalarValue::Int(1)));
        assert_eq!(group_g.get("max_a"), Some(&ScalarValue::Int(3)));
        let group_h = group_row(&rows, "h");
        assert_eq!(group_h.get("min_a"), Some(&ScalarValue::Int(5)));
        assert_eq!(group_h.get("max_a"), Some(&ScalarValue::Int(5)));
    }

    /// AC-0040-05 — agregados sin `GROUP BY` devuelven una única fila global.
    #[test] // @spec AC-0040-05
    fn test_ac_0040_05_aggregate_without_group_by() {
        let (_dir, mut database) = open_test_db("ac0040_05");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[(Some(1), "x"), (Some(2), "y"), (Some(3), "z")],
        );

        let rows = database
            .execute("SELECT COUNT(*), SUM(a), AVG(a), MIN(a), MAX(a) FROM t")
            .expect("select");
        assert_eq!(rows.len(), 1, "sin GROUP BY debe haber una sola fila");
        let row = &rows[0];
        assert_eq!(row.get("count"), Some(&ScalarValue::Int(3)));
        assert_eq!(row.get("sum_a"), Some(&ScalarValue::Int(6)));
        assert_eq!(row.get("avg_a"), Some(&ScalarValue::Float(2.0)));
        assert_eq!(row.get("min_a"), Some(&ScalarValue::Int(1)));
        assert_eq!(row.get("max_a"), Some(&ScalarValue::Int(3)));

        // BVA: tabla vacía → COUNT(*) = 0 y el resto NULL (semántica SQL).
        let (_empty_dir, mut empty) = open_test_db("ac0040_05_empty");
        create_ab_table(&mut empty);
        let global = empty
            .execute("SELECT COUNT(*), SUM(a), MIN(a) FROM t")
            .expect("select");
        assert_eq!(global.len(), 1);
        assert_eq!(global[0].get("count"), Some(&ScalarValue::Int(0)));
        assert_eq!(global[0].get("sum_a"), Some(&ScalarValue::Null));
        assert_eq!(global[0].get("min_a"), Some(&ScalarValue::Null));
    }

    /// NF-0040-02 — errores accionables de la agregación.
    #[test] // @spec NF-0040-02
    fn test_ac_0040_errors_are_actionable() {
        let (_dir, mut database) = open_test_db("ac0040_err");
        seed_table(&mut database);

        let ungrouped = database
            .execute("SELECT a FROM t GROUP BY b")
            .expect_err("columna a fuera de GROUP BY");
        assert!(
            matches!(ungrouped, RuscaError::TypeMismatch { .. }),
            "se esperaba TypeMismatch, se obtuvo {ungrouped:?}"
        );

        let missing = database
            .execute("SELECT a FROM t GROUP BY ausente")
            .expect_err("GROUP BY inexistente");
        assert!(
            matches!(missing, RuscaError::ColumnNotFound { ref column } if column == "ausente"),
            "se esperaba ColumnNotFound, se obtuvo {missing:?}"
        );

        let bad_type = database
            .execute("SELECT SUM(b) FROM t")
            .expect_err("SUM sobre texto");
        assert!(
            matches!(bad_type, RuscaError::TypeMismatch { .. }),
            "se esperaba TypeMismatch, se obtuvo {bad_type:?}"
        );
    }

    /// BVA — agregados sobre columnas flotantes (`SUM`/`AVG` tipo `Float`).
    #[test] // @spec AC-0040-06
    fn test_ac_0040_06_float_aggregates() {
        let (_dir, mut database) = open_test_db("ac0040_06");
        database
            .create_table(
                "f",
                vec![
                    ColumnDef {
                        name: "x".to_string(),
                        col_type: ColumnType::Float,
                    },
                    ColumnDef {
                        name: "g".to_string(),
                        col_type: ColumnType::Text,
                    },
                ],
            )
            .expect("create_table");
        for (value, group) in [(1.5_f64, "a"), (2.5, "a"), (10.0, "b")] {
            let mut scalars = ScalarMap::new();
            scalars.insert("x".to_string(), ScalarValue::Float(value));
            scalars.insert("g".to_string(), ScalarValue::Text(group.to_string()));
            database.insert("f", scalars).expect("insert");
        }

        let rows = database
            .execute("SELECT g, SUM(x), AVG(x) FROM f GROUP BY g")
            .expect("select");
        let group_a = rows
            .iter()
            .find(|row| row.get("g") == Some(&ScalarValue::Text("a".to_string())))
            .expect("grupo a");
        assert_eq!(group_a.get("sum_x"), Some(&ScalarValue::Float(4.0)));
        assert_eq!(group_a.get("avg_x"), Some(&ScalarValue::Float(2.0)));
        let group_b = rows
            .iter()
            .find(|row| row.get("g") == Some(&ScalarValue::Text("b".to_string())))
            .expect("grupo b");
        assert_eq!(group_b.get("sum_x"), Some(&ScalarValue::Float(10.0)));
    }

    /// BVA — `GROUP BY` con `ORDER BY` de un agregado y `LIMIT`.
    #[test] // @spec AC-0040-07
    fn test_ac_0040_07_group_by_order_limit() {
        let (_dir, mut database) = open_test_db("ac0040_07");
        create_ab_table(&mut database);
        seed_pairs(
            &mut database,
            &[
                (Some(1), "x"),
                (Some(2), "x"),
                (Some(3), "y"),
                (Some(4), "z"),
                (Some(5), "z"),
                (Some(6), "z"),
            ],
        );

        let rows = database
            .execute("SELECT b, COUNT(*) AS total FROM t GROUP BY b ORDER BY total DESC LIMIT 2")
            .expect("select");
        assert_eq!(rows.len(), 2, "LIMIT se aplica a las filas agregadas");
        assert_eq!(rows[0].get("b"), Some(&ScalarValue::Text("z".to_string())));
        assert_eq!(rows[0].get("total"), Some(&ScalarValue::Int(3)));
        assert_eq!(rows[1].get("b"), Some(&ScalarValue::Text("x".to_string())));
        assert_eq!(rows[1].get("total"), Some(&ScalarValue::Int(2)));

        let unknown = database
            .execute("SELECT b, COUNT(*) AS total FROM t GROUP BY b ORDER BY ausente")
            .expect_err("ORDER BY no proyectado");
        assert!(
            matches!(unknown, RuscaError::ColumnNotFound { ref column } if column == "ausente"),
            "se esperaba ColumnNotFound, se obtuvo {unknown:?}"
        );
    }

    proptest! {
        /// PBT — invariantes de agregados sobre datos no nulos:
        /// `COUNT(*) == n`, `SUM == suma manual` y `MIN <= AVG <= MAX`.
        #[test]
        fn prop_aggregate_invariants(
            values in prop::collection::vec(-1000i64..1000, 1..40),
        ) {
            let (_dir, mut database) = open_test_db("prop_agg");
            create_ab_table(&mut database);
            for value in &values {
                let mut scalars = ScalarMap::new();
                scalars.insert("a".to_string(), ScalarValue::Int(*value));
                scalars.insert("b".to_string(), ScalarValue::Text("g".to_string()));
                database.insert("t", scalars).expect("insert");
            }

            let rows = database
                .execute("SELECT b, COUNT(*), SUM(a), AVG(a), MIN(a), MAX(a) FROM t GROUP BY b")
                .expect("select");
            prop_assert_eq!(rows.len(), 1);
            let row = &rows[0];
            let count = match row.get("count") {
                Some(ScalarValue::Int(value)) => *value,
                other => panic!("count inesperado: {other:?}"),
            };
            let sum = match row.get("sum_a") {
                Some(ScalarValue::Int(value)) => *value,
                other => panic!("sum_a inesperado: {other:?}"),
            };
            let avg = match row.get("avg_a") {
                Some(ScalarValue::Float(value)) => *value,
                other => panic!("avg_a inesperado: {other:?}"),
            };
            let min = match row.get("min_a") {
                Some(ScalarValue::Int(value)) => *value,
                other => panic!("min_a inesperado: {other:?}"),
            };
            let max = match row.get("max_a") {
                Some(ScalarValue::Int(value)) => *value,
                other => panic!("max_a inesperado: {other:?}"),
            };
            prop_assert_eq!(count, values.len() as i64);
            prop_assert_eq!(sum, values.iter().sum::<i64>());
            prop_assert!(min <= max);
            prop_assert!(avg >= min as f64 && avg <= max as f64);
        }

        /// PBT — con `NULL` intercalados: `COUNT(*) == n`,
        /// `COUNT(a) == nº de no nulos` y `SUM` ignora los `NULL`.
        #[test]
        fn prop_aggregate_ignores_nulls(
            values in prop::collection::vec(prop::option::of(-1000i64..1000), 1..40),
        ) {
            let (_dir, mut database) = open_test_db("prop_agg_null");
            create_ab_table(&mut database);
            for value in &values {
                let scalar = value.map_or(ScalarValue::Null, ScalarValue::Int);
                let mut scalars = ScalarMap::new();
                scalars.insert("a".to_string(), scalar);
                scalars.insert("b".to_string(), ScalarValue::Text("g".to_string()));
                database.insert("t", scalars).expect("insert");
            }

            let rows = database
                .execute("SELECT COUNT(*), COUNT(a), SUM(a) FROM t GROUP BY b")
                .expect("select");
            prop_assert_eq!(rows.len(), 1);
            let row = &rows[0];
            let non_null: Vec<i64> = values.iter().filter_map(|value| *value).collect();
            let count_star = match row.get("count") {
                Some(ScalarValue::Int(value)) => *value,
                other => panic!("count inesperado: {other:?}"),
            };
            let count_a = match row.get("count_a") {
                Some(ScalarValue::Int(value)) => *value,
                other => panic!("count_a inesperado: {other:?}"),
            };
            prop_assert_eq!(count_star, values.len() as i64);
            prop_assert_eq!(count_a, non_null.len() as i64);
            if non_null.is_empty() {
                prop_assert_eq!(row.get("sum_a"), Some(&ScalarValue::Null));
            } else {
                let sum = match row.get("sum_a") {
                    Some(ScalarValue::Int(value)) => *value,
                    other => panic!("sum_a inesperado: {other:?}"),
                };
                prop_assert_eq!(sum, non_null.iter().sum::<i64>());
            }
        }
    }

    proptest! {
        /// PBT de monotonicidad: `ASC` es no decreciente con `NULL` al final;
        /// `DESC` es no creciente con `NULL` al principio (orden estable).
        #[test]
        fn prop_order_by_is_monotonic(
            inputs in prop::collection::vec(prop::option::of(-50i64..50), 1..40),
        ) {
            let (_dir, mut database) = open_test_db("prop_order");
            create_ab_table(&mut database);
            for (index, value) in inputs.iter().enumerate() {
                let scalar = value.map_or(ScalarValue::Null, ScalarValue::Int);
                let mut scalars = ScalarMap::new();
                scalars.insert("a".to_string(), scalar);
                scalars.insert("b".to_string(), ScalarValue::Text(format!("v{index}")));
                database.insert("t", scalars).expect("insert");
            }

            let ascending = database
                .execute("SELECT a FROM t ORDER BY a ASC")
                .expect("asc");
            let asc_values = column_a(&ascending);
            let first_null = asc_values.iter().take_while(|value| value.is_some()).count();
            prop_assert_eq!(asc_values.len(), inputs.len());
            prop_assert!(asc_values[first_null..].iter().all(Option::is_none));
            for pair in asc_values[..first_null].windows(2) {
                prop_assert!(pair[0] <= pair[1], "ASC no monótono: {pair:?}");
            }

            let descending = database
                .execute("SELECT a FROM t ORDER BY a DESC")
                .expect("desc");
            let desc_values = column_a(&descending);
            let start = desc_values.iter().take_while(|value| value.is_none()).count();
            prop_assert!(desc_values[..start].iter().all(Option::is_none));
            for pair in desc_values[start..].windows(2) {
                prop_assert!(pair[0] >= pair[1], "DESC no antimonótono: {pair:?}");
            }
        }
    }
}
