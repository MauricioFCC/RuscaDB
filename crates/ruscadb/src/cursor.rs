//! Cursores reanudables sobre un snapshot (SPEC-0216).
//!
//! Un [`ResultCursor`] fija la visibilidad MVCC en el momento de abrirse y
//! entrega filas por lotes sin materializar el resultado completo. La fase 1
//! re-escanea el heap desde el inicio en cada `fetch` (coste `O(N)` por lote,
//! memoria `O(n)`); la fase 2 podrá conservar un locator de página para
//! amortizar el coste a `O(n)` total. No se usa un `Vec<Row>` del resultado
//! completo: eso violaría el requisito de memoria de la spec.

use ruscadb_query::{Expr, Select, Statement, parse_statement};
use ruscadb_txn::Snapshot;

use crate::catalog::{Catalog, TableDef};
use crate::database::Database;
use crate::executor::{Row, is_visible, keeps_row, materialize_subqueries_ctx, project_row};
use crate::heap::{RowLocator, heap_for_each_from};
use ruscadb_core::RuscaError;
use ruscadb_query::limits::IMPLICIT_LIMIT;

/// Cursor reanudable sobre un `SELECT` simple y un snapshot fijo.
///
/// Se crea con [`Database::cursor`]. El cursor conserva el esquema, el filtro
/// ya materializado y la lista de páginas del heap en el instante de apertura;
/// las escrituras posteriores no alteran su resultado.
pub struct ResultCursor {
    /// Texto original (auditoría y diagnóstico).
    query: String,
    /// Consulta analizada (proyección, offset y límite).
    select: Select,
    /// Tabla fijada al abrir el cursor.
    table: TableDef,
    /// Filtro con subconsultas ya materializadas.
    filter: Option<Expr>,
    /// Vista de visibilidad fija.
    snapshot: Snapshot,
    /// Filas ya entregadas (después del `OFFSET`).
    position: usize,
    /// Tope total de filas entregadas (`min(LIMIT, max_result_rows)`).
    limit: usize,
    /// `true` cuando no quedan filas o se alcanzó el tope.
    finished: bool,
    /// ?ltimo locator entregado (fase 2: reanudaci?n sin re-scan).
    last: Option<RowLocator>,
    /// `OFFSET` pendiente en el primer fetch.
    pending_offset: usize,
}

impl std::fmt::Debug for ResultCursor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResultCursor")
            .field("query", &self.query)
            .field("table", &self.table.name)
            .field("position", &self.position)
            .field("limit", &self.limit)
            .field("finished", &self.finished)
            .finish()
    }
}

impl Database {
    /// Abre un cursor reanudable sobre un `SELECT` simple.
    ///
    /// Acepta las mismas formas que [`Database::execute_stream`]: `SELECT`
    /// sin JOIN, KNN, TRAVERSE, MATCH, agregados, ventanas, `ORDER BY`,
    /// `DISTINCT`, expresiones ni paths. Las formas que requieren
    /// materializar deben ejecutarse con [`Database::execute`].
    ///
    /// Args:
    ///     query: Texto RQL del `SELECT`.
    ///
    /// Returns:
    ///     Cursor con snapshot, proyección y tope de filas fijados.
    ///
    /// Errors:
    ///     [`RuscaError::ParseError`] si el texto no parsea;
    ///     [`RuscaError::TypeMismatch`] si la forma no es streaming;
    ///     errores de catálogo o de materialización del filtro.
    ///
    /// Example:
    ///     ```no_run
    ///     # use ruscadb::{Database, RuscaError};
    ///     # fn demo(db: &mut Database) -> Result<(), RuscaError> {
    ///     let mut cursor = db.cursor("SELECT * FROM t WHERE k > 0")?;
    ///     loop {
    ///         let rows = cursor.fetch(db, 100)?;
    ///         if rows.is_empty() { break; }
    ///     }
    ///     # Ok(())
    ///     # }
    ///     ```
    pub fn cursor(&mut self, query: &str) -> Result<ResultCursor, RuscaError> {
        let statement = parse_statement(query)?;
        let Statement::Select(select) = statement else {
            return Err(RuscaError::TypeMismatch {
                message: format!("cursor solo admite SELECT simple; usa execute() para: {query}"),
            });
        };
        crate::executor::streaming::reject_non_streamable(&select)?;
        let snapshot = self.snapshot();
        let catalog = Catalog::load(self)?;
        let table = catalog.get(&select.from)?.clone();
        let filter = match select.filter.clone() {
            Some(filter) => Some(materialize_subqueries_ctx(
                self,
                &filter,
                &snapshot,
                &std::collections::BTreeMap::new(),
            )?),
            None => None,
        };
        let limit = usize::try_from(select.limit.unwrap_or(IMPLICIT_LIMIT))
            .unwrap_or(usize::MAX)
            .min(self.max_result_rows.unwrap_or(usize::MAX));
        let pending_offset = select.offset.unwrap_or(0) as usize;
        self.note_audit("cursor", query);
        Ok(ResultCursor {
            query: query.to_string(),
            select,
            table,
            filter,
            snapshot,
            position: 0,
            limit,
            finished: limit == 0,
            last: None,
            pending_offset,
        })
    }
}

impl ResultCursor {
    /// Texto RQL original del cursor.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Filas entregadas hasta ahora (después del `OFFSET`).
    pub fn position(&self) -> usize {
        self.position
    }

    /// Tope total de filas que puede entregar el cursor.
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// `true` si el cursor ya no entregará más filas.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Entrega hasta `max_rows` filas y avanza la posición.
    ///
    /// El coste de la fase 1 es `O(N)` por llamada (re-escaneo del heap desde
    /// el inicio) y la memoria es `O(max_rows)`. No se materializa el resto
    /// del resultado. Con `max_rows == 0` devuelve vacío sin avanzar.
    ///
    /// Args:
    ///     database: Base sobre la que se reanuda el cursor.
    ///     max_rows: Máximo de filas a entregar en este lote.
    ///
    /// Returns:
    ///     Filas proyectadas en orden estable de heap; vacío si terminó.
    ///
    /// Errors:
    ///     Errores de E/S, corrupción de página, presupuesto de query o de
    ///     evaluación del filtro/proyección.
    pub fn fetch(
        &mut self,
        database: &mut Database,
        max_rows: usize,
    ) -> Result<Vec<Row>, RuscaError> {
        if self.finished || max_rows == 0 {
            return Ok(Vec::new());
        }
        let remaining = self.limit.saturating_sub(self.position);
        let target = max_rows.min(remaining);
        if target == 0 {
            self.finished = true;
            return Ok(Vec::new());
        }

        let started = std::time::Instant::now();
        let start = self.last;
        let mut pending_offset = self.pending_offset;
        let budget = database.query_budget();
        let mut emitted = 0usize;
        let mut last = self.last;
        let mut scanned = 0u64;
        let mut hit_target = false;
        let mut rows: Vec<Row> = Vec::with_capacity(target);

        heap_for_each_from(database, &self.table, start, |locator, record| {
            budget.check(scanned)?;
            scanned += 1;
            if !is_visible(&self.snapshot, &record)
                || !keeps_row(&self.table, self.filter.as_ref(), &record)?
            {
                return Ok(true);
            }
            if start.is_none() && pending_offset > 0 {
                pending_offset -= 1;
                return Ok(true);
            }
            if emitted >= target {
                hit_target = true;
                return Ok(false);
            }
            rows.push(project_row(
                &self.table,
                &self.select.projection,
                &record.scalars,
            )?);
            last = Some(locator);
            emitted += 1;
            if emitted >= target {
                hit_target = true;
                return Ok(false);
            }
            Ok(true)
        })?;

        self.pending_offset = 0;
        self.last = last;
        self.position += emitted;
        if self.position >= self.limit || (!hit_target && emitted < target) {
            self.finished = true;
        }
        let nanos = started.elapsed().as_nanos() as u64;
        database.note_execution(emitted, nanos);
        database.note_audit("cursor_fetch", &self.query);
        Ok(rows)
    }
}
