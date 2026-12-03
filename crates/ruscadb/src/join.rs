//! Ejecutor del `INNER JOIN` por igualdad (SPEC-0052, FR-0052-01/02/03).
//!
//! [`execute_join_at`] resuelve `SELECT ... FROM a JOIN b ON a.x = b.y` con
//! nested-loop sobre la tabla exterior y lookups puntuales en la interior:
//! usa el índice secundario ([`index_lookup_eq`](crate::index::index_lookup_eq))
//! cuando la columna interior está indexada y un barrido filtrado en caso
//! contrario. Ambas tablas aportan solo sus filas visibles para el snapshot
//! MVCC (los mismos candidatos visibles que el `SELECT` normal). Las filas
//! fusionadas usan columnas prefijadas `tabla.columna`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use ruscadb_core::{Record, RecordId, RuscaError, ScalarValue};
use ruscadb_query::{CompareOp, Expr, JoinClause, JoinKind, Projection, Select};
use ruscadb_txn::Snapshot;

use crate::catalog::TableDef;
use crate::database::Database;
use crate::executor::{Row, is_visible};
use crate::heap::{heap_read, heap_scan};
use crate::index::index_lookup_eq;

mod spill;

/// Lados resueltos del `ON`: exterior (`FROM`) e interior (`JOIN`).
struct JoinSides {
    /// Definición de la tabla exterior (`FROM`).
    outer: TableDef,
    /// Columna de igualdad en la tabla exterior.
    outer_column: String,
    /// Definición de la tabla interior (`JOIN`).
    inner: TableDef,
    /// Columna de igualdad en la tabla interior.
    inner_column: String,
}

/// Ejecuta un `SELECT` con `JOIN` y visibilidad "as of" `snapshot`.
///
/// Args:
///     database: Base abierta.
///     select: Consulta analizada (con `join` presente).
///     join: Cláusula `JOIN` ya parseada.
///     snapshot: Vista fija de visibilidad MVCC.
///
/// Returns:
///     Filas emparejadas y proyectadas (hasta `LIMIT`).
///
/// Errors:
///     [`RuscaError::TableNotFound`] / [`RuscaError::ColumnNotFound`] ante
///     errores de esquema; [`RuscaError::TypeMismatch`] si la consulta combina
///     el `JOIN` con cláusulas fuera de alcance o pide columnas ambiguas.
/// Estrategia de ejecución de un join elegida por coste (SPEC-0201).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JoinStrategy {
    /// Lookup por índice interior por cada fila exterior.
    IndexNestedLoop,
    /// Build/probe con hash (SPEC-0200).
    HashJoin,
    /// Producto cartesiano (`CROSS JOIN`).
    NestedLoop,
}

impl JoinStrategy {
    /// Nombre estable para `EXPLAIN`.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::IndexNestedLoop => "IndexNestedLoop",
            Self::HashJoin => "HashJoin",
            Self::NestedLoop => "NestedLoop",
        }
    }
}

/// Elige índice interior vs hash join comparando costes estimados.
fn choose_join_strategy(sides: &JoinSides, outer: usize, inner: usize) -> JoinStrategy {
    if inner_is_indexed(sides) {
        let outer_rows = outer.max(1) as f64;
        let inner_rows = inner.max(1) as f64;
        let indexed = outer_rows * inner_rows.log2().max(1.0);
        let hashed = outer_rows + inner_rows;
        if indexed < hashed {
            return JoinStrategy::IndexNestedLoop;
        }
    }
    JoinStrategy::HashJoin
}

/// Calcula la estrategia de join para `EXPLAIN` sin ejecutarlo.
///
/// Args:
///     database: Base abierta.
///     select: Consulta con la tabla exterior.
///     join: Cláusula de join.
///
/// Returns:
///     La estrategia elegida por coste.
///
/// Errors:
///     Las de resolución de tablas/columnas.
pub(crate) fn join_strategy_for(
    database: &mut Database,
    select: &Select,
    join: &JoinClause,
) -> Result<(JoinStrategy, u64), RuscaError> {
    if join.kind == JoinKind::Cross {
        return Ok((JoinStrategy::NestedLoop, 0));
    }
    let sides = resolve_sides(database, select, join)?;
    let snapshot = database.snapshot();
    let outer = visible_records(database, &sides.outer, &snapshot)?.len();
    let inner = visible_records(database, &sides.inner, &snapshot)?.len();
    let estimated = match (database.stats(&select.from), database.stats(&join.table)) {
        (Some(outer_stats), Some(inner_stats)) => {
            outer_stats.join_cardinality(&sides.outer_column, inner_stats, &sides.inner_column)
        }
        _ => (outer as u64).saturating_mul(inner as u64).max(1),
    };
    Ok((choose_join_strategy(&sides, outer, inner), estimated))
}

pub(crate) fn execute_join_at(
    database: &mut Database,
    select: &Select,
    join: &JoinClause,
    snapshot: &Snapshot,
) -> Result<Vec<Row>, RuscaError> {
    reject_unsupported(select)?;
    if join.kind == JoinKind::Cross {
        return cross_join(database, select, join, snapshot);
    }
    let sides = resolve_sides(database, select, join)?;
    if matches!(join.kind, JoinKind::Inner | JoinKind::Left)
        && let Some(budget) = database.memory_budget()
        && sides.inner.pages.len().saturating_mul(4096) > budget.max(1) / 2
    {
        return spill::execute(database, select, join, snapshot, &sides, budget);
    }
    let outer_rows = visible_records(database, &sides.outer, snapshot)?;
    let inner_rows = visible_records(database, &sides.inner, snapshot)?;
    let mut merged = Vec::new();
    let mut outer_matched = vec![false; outer_rows.len()];
    let mut inner_matched: HashSet<RecordId> = HashSet::new();
    let strategy = choose_join_strategy(&sides, outer_rows.len(), inner_rows.len());
    if strategy == JoinStrategy::IndexNestedLoop {
        for (index, outer) in outer_rows.iter().enumerate() {
            let key = join_value(&sides.outer, &sides.outer_column, outer);
            for inner in inner_matches_indexed(database, &sides, &key, snapshot)? {
                outer_matched[index] = true;
                inner_matched.insert(inner.id);
                merged.push(merge_rows(&sides, outer, &inner));
            }
        }
    } else {
        // SPEC-0200: hash join para igualdad sin índice en el lado interior.
        // Antes era un nested loop O(n·m); ahora O(n+m) esperado.
        let mut buckets: HashMap<JoinKey, Vec<&Record>> = HashMap::new();
        for inner in &inner_rows {
            if let Some(key) = join_key(&join_value(&sides.inner, &sides.inner_column, inner)) {
                buckets.entry(key).or_default().push(inner);
            }
        }
        for (index, outer) in outer_rows.iter().enumerate() {
            let key = join_value(&sides.outer, &sides.outer_column, outer);
            let Some(candidates) = join_key(&key).and_then(|key| buckets.get(&key)) else {
                continue;
            };
            for inner in candidates {
                outer_matched[index] = true;
                inner_matched.insert(inner.id);
                merged.push(merge_rows(&sides, outer, inner));
            }
        }
    }
    // LEFT/FULL: filas exteriores sin contraparte (interiores a NULL).
    if matches!(join.kind, JoinKind::Left | JoinKind::Full) {
        for (index, outer) in outer_rows.iter().enumerate() {
            if !outer_matched[index] {
                merged.push(merge_outer_only(&sides, outer));
            }
        }
    }
    // RIGHT/FULL: filas interiores sin contraparte (exteriores a NULL).
    if matches!(join.kind, JoinKind::Right | JoinKind::Full) {
        for inner in &inner_rows {
            if !inner_matched.contains(&inner.id) {
                merged.push(merge_inner_only(&sides, inner));
            }
        }
    }
    // SPEC-0108: WHERE y ORDER BY sobre las filas fusionadas.
    let merged = apply_join_filter_and_sort(&merged, select)?;
    project_all(&sides, &merged, select)
}

/// Ejecuta un `CROSS JOIN` (producto cartesiano, sin `ON`).
///
/// Args:
///     database: Base abierta.
///     select: Consulta analizada (aporta la tabla exterior).
///     join: Cláusula `CROSS JOIN` (aporta la tabla interior).
///     snapshot: Vista fija de visibilidad MVCC.
///
/// Returns:
///     Todas las combinaciones de filas visibles, proyectadas.
///
/// Errors:
///     [`RuscaError::TableNotFound`] si una tabla no existe.
fn cross_join(
    database: &mut Database,
    select: &Select,
    join: &JoinClause,
    snapshot: &Snapshot,
) -> Result<Vec<Row>, RuscaError> {
    let catalog = crate::catalog::Catalog::load(database)?;
    let sides = JoinSides {
        outer: catalog.get(&select.from)?.clone(),
        outer_column: String::new(),
        inner: catalog.get(&join.table)?.clone(),
        inner_column: String::new(),
    };
    let outer_rows = visible_records(database, &sides.outer, snapshot)?;
    let inner_rows = visible_records(database, &sides.inner, snapshot)?;
    let mut merged = Vec::with_capacity(outer_rows.len() * inner_rows.len());
    for outer in &outer_rows {
        for inner in &inner_rows {
            merged.push(merge_rows(&sides, outer, inner));
        }
    }
    let merged = apply_join_filter_and_sort(&merged, select)?;
    project_all(&sides, &merged, select)
}

/// Rechaza las cláusulas fuera del alcance de SPEC-0052.
///
/// Args:
///     select: Consulta analizada con `JOIN`.
///
/// Returns:
///     `Ok(())` si solo usa proyección y `LIMIT`.
///
/// Errors:
///     [`RuscaError::TypeMismatch`] si combina `JOIN` con agregados,
///     `GROUP BY`, `KNN` o `TRAVERSE`.
fn reject_unsupported(select: &Select) -> Result<(), RuscaError> {
    if !select.aggregates.is_empty() || !select.group_by.is_empty() {
        return Err(join_unsupported("agregados o GROUP BY"));
    }
    if select.knn.is_some() || select.traverse.is_some() {
        return Err(join_unsupported("KNN o TRAVERSE"));
    }
    Ok(())
}

/// Construye el error de cláusula no soportada con `JOIN`.
///
/// Args:
///     clause: Cláusula que se intentó combinar con el `JOIN`.
///
/// Returns:
///     Un [`RuscaError::TypeMismatch`] accionable.
fn join_unsupported(clause: &str) -> RuscaError {
    RuscaError::TypeMismatch {
        message: format!(
            "{clause} no se admite con JOIN (SPEC-0052/SPEC-0099: solo SELECT <cols|*> FROM a [INNER|LEFT [OUTER]] JOIN b ON a.x = b.y [LIMIT n] [OFFSET m])"
        ),
    }
}

/// Resuelve los lados del `ON` contra el catálogo (exterior = `FROM`).
///
/// Args:
///     database: Base abierta (para cargar el catálogo).
///     select: Consulta (aporta la tabla exterior `from`).
///     join: Cláusula `JOIN` (aporta la tabla interior y los lados del `ON`).
///
/// Returns:
///     Los [`JoinSides`] con ambas definiciones y columnas de igualdad.
///
/// Errors:
///     [`RuscaError::TableNotFound`] si un lado referencia una tabla ajena;
///     [`RuscaError::TypeMismatch`] si el `ON` no cruza ambas tablas;
///     [`RuscaError::ColumnNotFound`] si una columna no existe.
fn resolve_sides(
    database: &mut Database,
    select: &Select,
    join: &JoinClause,
) -> Result<JoinSides, RuscaError> {
    let catalog = crate::catalog::Catalog::load(database)?;
    let outer = catalog.get(&select.from)?.clone();
    let inner = catalog.get(&join.table)?.clone();
    let (Some(left), Some(right)) = (&join.left, &join.right) else {
        return Err(RuscaError::TypeMismatch {
            message: "el ON del JOIN es obligatorio salvo en CROSS JOIN".to_string(),
        });
    };
    for side in [left, right] {
        if side.table != select.from && side.table != join.table {
            return Err(RuscaError::TableNotFound {
                table: side.table.clone(),
            });
        }
    }
    let crossed = (left.table == select.from && right.table == join.table)
        || (right.table == select.from && left.table == join.table);
    if !crossed {
        return Err(RuscaError::TypeMismatch {
            message: format!(
                "el ON del JOIN debe cruzar ambas tablas ('{}.x = {}.y'), no '{}' con '{}'",
                select.from, join.table, left.table, right.table
            ),
        });
    }
    let (outer_column, inner_column) = if left.table == select.from {
        (left.column.clone(), right.column.clone())
    } else {
        (right.column.clone(), left.column.clone())
    };
    outer.column_type(&outer_column)?;
    inner.column_type(&inner_column)?;
    Ok(JoinSides {
        outer,
        outer_column,
        inner,
        inner_column,
    })
}

/// Indica si la columna interior tiene índice secundario (lookup puntual).
///
/// Args:
///     sides: Lados resueltos del `JOIN`.
///
/// Returns:
///     `true` si la tabla interior indexa su columna de igualdad (SPEC-0104:
///     basta con que esa columna esté entre los índices de la tabla).
fn inner_is_indexed(sides: &JoinSides) -> bool {
    sides
        .inner
        .index_for(&sides.inner_column)
        .is_some_and(|_| true)
}

/// Lee las filas visibles de una tabla para el snapshot (como el `SELECT`).
///
/// Args:
///     database: Base abierta.
///     table: Definición de la tabla.
///     snapshot: Vista fija de visibilidad MVCC.
///
/// Returns:
///     Los registros visibles, en orden de inserción.
fn visible_records(
    database: &mut Database,
    table: &TableDef,
    snapshot: &Snapshot,
) -> Result<Vec<Record>, RuscaError> {
    let mut records = Vec::new();
    for (_, record) in heap_scan(database, table)? {
        if is_visible(snapshot, &record) {
            records.push(record);
        }
    }
    Ok(records)
}

/// Extrae el valor de igualdad de un registro (ausente → `NULL`).
///
/// Args:
///     table: Definición de la tabla (no usada para validar; firma simétrica).
///     column: Columna de igualdad.
///     record: Registro origen.
///
/// Returns:
///     El escalar de la columna, o `NULL` si falta.
fn join_value(_table: &TableDef, column: &str, record: &Record) -> ScalarValue {
    record
        .scalars
        .get(column)
        .cloned()
        .unwrap_or(ScalarValue::Null)
}

/// Busca las filas interiores visibles que igualan `key` por índice.
///
/// Args:
///     database: Base abierta.
///     sides: Lados resueltos del `JOIN`.
///     key: Valor exterior (`NULL` nunca empareja).
///     snapshot: Vista fija de visibilidad MVCC.
///
/// Returns:
///     Los registros interiores visibles con clave igual (re-verificada).
fn inner_matches_indexed(
    database: &mut Database,
    sides: &JoinSides,
    key: &ScalarValue,
    snapshot: &Snapshot,
) -> Result<Vec<Record>, RuscaError> {
    if *key == ScalarValue::Null {
        return Ok(Vec::new());
    }
    let mut matches = Vec::new();
    for locator in index_lookup_eq(database, &sides.inner, &sides.inner_column, key)? {
        let record = heap_read(database, locator)?;
        let candidate = join_value(&sides.inner, &sides.inner_column, &record);
        if is_visible(snapshot, &record) && keys_equal(key, &candidate) {
            matches.push(record);
        }
    }
    Ok(matches)
}

/// Clave normalizada para el hash join (SPEC-0200).
///
/// Los numéricos se normalizan a `f64` para replicar la coerción de
/// [`keys_equal`] (`Int`/`UInt`/`Float`); `NaN` y los tipos sin igualdad
/// (`Null`, `TimestampMillis`, `Bytes`) no generan clave.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum JoinKey {
    /// Número normalizado por sus bits IEEE-754 (`-0.0` → `0.0`).
    Number(u64),
    /// Texto exacto.
    Text(String),
    /// Booleano exacto.
    Bool(bool),
}

/// Convierte una clave de join en su forma hashable.
///
/// Args:
///     value: Valor de la columna de igualdad.
///
/// Returns:
///     `Some(JoinKey)` si el valor puede emparejar; `None` si nunca iguala.
fn join_key(value: &ScalarValue) -> Option<JoinKey> {
    match value {
        ScalarValue::Int(number) => Some(JoinKey::Number((*number as f64).to_bits())),
        ScalarValue::UInt(number) => Some(JoinKey::Number((*number as f64).to_bits())),
        ScalarValue::Float(number) => {
            if number.is_nan() {
                return None;
            }
            let normalized = if *number == 0.0 { 0.0 } else { *number };
            Some(JoinKey::Number(normalized.to_bits()))
        }
        ScalarValue::Text(text) => Some(JoinKey::Text(text.clone())),
        ScalarValue::Bool(flag) => Some(JoinKey::Bool(*flag)),
        _ => None,
    }
}

/// Compara dos claves de igualdad (`NULL` nunca iguala; `Int↔Float` con coerción).
///
/// Args:
///     left: Clave exterior.
///     right: Clave interior.
///
/// Returns:
///     `true` si ambas claves no nulas son iguales.
fn keys_equal(left: &ScalarValue, right: &ScalarValue) -> bool {
    match (left, right) {
        (ScalarValue::Null, _) | (_, ScalarValue::Null) => false,
        (ScalarValue::Int(first), ScalarValue::Int(second)) => first == second,
        (ScalarValue::UInt(first), ScalarValue::UInt(second)) => first == second,
        (ScalarValue::Text(first), ScalarValue::Text(second)) => first == second,
        (ScalarValue::Bool(first), ScalarValue::Bool(second)) => first == second,
        (ScalarValue::Float(first), ScalarValue::Float(second)) => {
            first.partial_cmp(second).is_some_and(|order| order.is_eq())
        }
        (ScalarValue::Int(number), ScalarValue::Float(other))
        | (ScalarValue::Float(other), ScalarValue::Int(number)) => (*number as f64)
            .partial_cmp(other)
            .is_some_and(|order| order.is_eq()),
        (ScalarValue::UInt(number), ScalarValue::Float(other))
        | (ScalarValue::Float(other), ScalarValue::UInt(number)) => (*number as f64)
            .partial_cmp(other)
            .is_some_and(|order| order.is_eq()),
        (ScalarValue::Int(first), ScalarValue::UInt(second)) => {
            (*first >= 0) && (*first as u64 == *second)
        }
        (ScalarValue::UInt(first), ScalarValue::Int(second)) => {
            (*second >= 0) && (*first == *second as u64)
        }
        _ => false,
    }
}

/// Fusiona un par emparejado con columnas prefijadas `tabla.columna`.
///
/// Args:
///     sides: Lados resueltos (aportan los nombres de tabla).
///     outer: Registro exterior.
///     inner: Registro interior.
///
/// Returns:
///     La fila fusionada (ausente → `NULL`).
fn merge_rows(sides: &JoinSides, outer: &Record, inner: &Record) -> Row {
    let mut row = Row::new();
    fill_side(&mut row, &sides.outer, Some(outer));
    fill_side(&mut row, &sides.inner, Some(inner));
    row
}

/// Fusiona una fila exterior sin contraparte (columnas interiores a `NULL`).
///
/// Args:
///     sides: Lados resueltos (aportan los nombres de tabla y columnas).
///     outer: Registro exterior sin emparejamiento.
///
/// Returns:
///     La fila fusionada con el lado interior en `NULL` (`LEFT JOIN`).
fn merge_outer_only(sides: &JoinSides, outer: &Record) -> Row {
    let mut row = Row::new();
    fill_side(&mut row, &sides.outer, Some(outer));
    fill_side(&mut row, &sides.inner, None);
    row
}

/// Fusiona una fila interior sin contraparte (columnas exteriores a `NULL`).
///
/// Args:
///     sides: Lados resueltos (aportan los nombres de tabla y columnas).
///     inner: Registro interior sin emparejamiento.
///
/// Returns:
///     La fila fusionada con el lado exterior en `NULL` (`RIGHT`/`FULL JOIN`).
fn merge_inner_only(sides: &JoinSides, inner: &Record) -> Row {
    let mut row = Row::new();
    fill_side(&mut row, &sides.outer, None);
    fill_side(&mut row, &sides.inner, Some(inner));
    row
}

/// Vuelca las columnas de un lado en la fila fusionada (prefijo `tabla.col`).
///
/// Args:
///     row: Fila fusionada en construcción.
///     table: Definición de la tabla del lado.
///     record: Registro del lado, o `None` para emitir todas las columnas `NULL`.
fn fill_side(row: &mut Row, table: &TableDef, record: Option<&Record>) {
    for column in table.columns.iter().map(|definition| &definition.name) {
        let value = record
            .and_then(|record| record.scalars.get(column).cloned())
            .unwrap_or(ScalarValue::Null);
        row.insert(format!("{}.{column}", table.name), value);
    }
}

/// Proyecta todas las filas fusionadas y aplica `LIMIT`.
///
/// Args:
///     sides: Lados resueltos (esquemas para validar la proyección).
///     merged: Filas fusionadas con columnas prefijadas.
///     select: Consulta (aporta proyección y `LIMIT`).
///
/// Returns:
///     Las filas de salida (hasta `LIMIT`).
///
/// Errors:
///     [`RuscaError::ColumnNotFound`] si una columna no existe;
///     [`RuscaError::TypeMismatch`] si una columna no cualificada colisiona.
fn project_all(sides: &JoinSides, merged: &[Row], select: &Select) -> Result<Vec<Row>, RuscaError> {
    let mut rows = Vec::with_capacity(merged.len());
    for fused in merged {
        rows.push(project_row(sides, fused, &select.projection)?);
    }
    if select.distinct {
        crate::executor::dedup_rows(&mut rows);
    }
    let offset = select.offset.unwrap_or(0) as usize;
    let limit = select.limit.map_or(usize::MAX, |value| value as usize);
    Ok(rows.into_iter().skip(offset).take(limit).collect())
}

/// Proyecta una fila fusionada (cualificadas directas; resto con regla de colisión).
///
/// Args:
///     sides: Lados resueltos (esquemas para validar la proyección).
///     fused: Fila fusionada con columnas prefijadas.
///     projection: Proyección pedida (`*` o lista de columnas).
///
/// Returns:
///     La fila de salida.
///
/// Errors:
///     [`RuscaError::ColumnNotFound`] si la columna (o su tabla) no existe;
///     [`RuscaError::TypeMismatch`] si una columna sin cualificar está en ambas.
fn project_row(sides: &JoinSides, fused: &Row, projection: &Projection) -> Result<Row, RuscaError> {
    let Projection::Columns(columns) = projection else {
        return Ok(fused.clone());
    };
    let mut row = Row::new();
    for name in columns {
        if let Some((table, column)) = name.split_once('.') {
            row.insert(name.clone(), qualified_value(sides, fused, table, column)?);
        } else {
            let (owner, value) = unqualified_value(sides, fused, name)?;
            row.insert(owner, value);
        }
    }
    Ok(row)
}

/// Resuelve una columna cualificada `tabla.columna` en la fila fusionada.
///
/// Args:
///     sides: Lados resueltos (para validar tabla y columna).
///     fused: Fila fusionada con columnas prefijadas.
///     table: Tabla pedida (debe ser una de las dos).
///     column: Columna pedida (debe existir en su tabla).
///
/// Returns:
///     El valor fusionado (o `NULL` si falta).
///
/// Errors:
///     [`RuscaError::TableNotFound`] si la tabla no participa en el `JOIN`;
///     [`RuscaError::ColumnNotFound`] si la columna no existe en su tabla.
fn qualified_value(
    sides: &JoinSides,
    fused: &Row,
    table: &str,
    column: &str,
) -> Result<ScalarValue, RuscaError> {
    let definition = if table == sides.outer.name {
        &sides.outer
    } else if table == sides.inner.name {
        &sides.inner
    } else {
        return Err(RuscaError::TableNotFound {
            table: table.to_string(),
        });
    };
    definition.column_type(column)?;
    Ok(fused
        .get(&format!("{table}.{column}"))
        .cloned()
        .unwrap_or(ScalarValue::Null))
}

/// Resuelve una columna sin cualificar (única dueña o error por colisión).
///
/// Args:
///     sides: Lados resueltos (esquemas para localizar la columna).
///     fused: Fila fusionada con columnas prefijadas.
///     name: Columna pedida sin cualificar.
///
/// Returns:
///     `(clave de salida, valor)`: la clave es `name` tal cual.
///
/// Errors:
///     [`RuscaError::ColumnNotFound`] si no está en ninguna tabla;
///     [`RuscaError::TypeMismatch`] si está en ambas (exige cualificación).
fn unqualified_value(
    sides: &JoinSides,
    fused: &Row,
    name: &str,
) -> Result<(String, ScalarValue), RuscaError> {
    let in_outer = sides.outer.column_type(name).is_ok();
    let in_inner = sides.inner.column_type(name).is_ok();
    if in_outer && in_inner {
        return Err(RuscaError::TypeMismatch {
            message: format!(
                "la columna '{name}' está en ambas tablas (cualifícala como '{}.{name}' o '{}.{name}')",
                sides.outer.name, sides.inner.name
            ),
        });
    }
    let Some(owner) = (if in_outer {
        Some(sides.outer.name.clone())
    } else if in_inner {
        Some(sides.inner.name.clone())
    } else {
        None
    }) else {
        return Err(RuscaError::ColumnNotFound {
            column: name.to_string(),
        });
    };
    Ok((
        name.to_string(),
        fused
            .get(&format!("{owner}.{name}"))
            .cloned()
            .unwrap_or(ScalarValue::Null),
    ))
}
/// Aplica `WHERE` y `ORDER BY` sobre las filas fusionadas (SPEC-0108).
fn apply_join_filter_and_sort(merged: &[Row], select: &Select) -> Result<Vec<Row>, RuscaError> {
    let mut out = merged.to_vec();
    if let Some(filter) = &select.filter {
        let mut filtered = Vec::with_capacity(out.len());
        for row in out {
            if eval_join_filter(filter, &row)? {
                filtered.push(row);
            }
        }
        out = filtered;
    }
    if let Some(order_by) = &select.order_by {
        out.sort_by(|left, right| {
            let left_value = join_row_value(left, &order_by.column).unwrap_or(ScalarValue::Null);
            let right_value = join_row_value(right, &order_by.column).unwrap_or(ScalarValue::Null);
            let ordering = compare_join_scalars(&left_value, &right_value);
            if order_by.desc {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    Ok(out)
}

/// Eval�a un filtro `WHERE` sobre una fila fusionada (SPEC-0108).
fn eval_join_filter(expression: &Expr, row: &Row) -> Result<bool, RuscaError> {
    match expression {
        Expr::And(left, right) => Ok(eval_join_filter(left, row)? && eval_join_filter(right, row)?),
        Expr::Compare { left, op, right } => {
            let first = eval_join_operand(left, row)?;
            let second = eval_join_operand(right, row)?;
            compare_join_values(*op, &first, &second)
        }
        _ => Err(RuscaError::TypeMismatch {
            message: "el filtro WHERE del JOIN debe ser una comparacion o AND de comparaciones"
                .to_string(),
        }),
    }
}

/// Eval�a un operando del filtro sobre una fila fusionada (SPEC-0108).
fn eval_join_operand(expression: &Expr, row: &Row) -> Result<ScalarValue, RuscaError> {
    match expression {
        Expr::Column(name) => Ok(join_row_value(row, name).unwrap_or(ScalarValue::Null)),
        Expr::Int(number) => Ok(ScalarValue::Int(*number)),
        Expr::Float(number) => Ok(ScalarValue::Float(*number)),
        Expr::Text(text) => Ok(ScalarValue::Text(text.clone())),
        _ => Err(RuscaError::TypeMismatch {
            message: "operando no soportado en el filtro del JOIN".to_string(),
        }),
    }
}

/// Obtiene el valor de una columna en una fila fusionada, admitiendo nombre
/// cualificado (`tabla.columna`) o no cualificado si es unico (SPEC-0108).
fn join_row_value(row: &Row, name: &str) -> Option<ScalarValue> {
    if let Some(value) = row.get(name) {
        return Some(value.clone());
    }
    let suffix = format!(".{name}");
    let matches: Vec<&String> = row.keys().filter(|key| key.ends_with(&suffix)).collect();
    if matches.len() == 1 {
        row.get(matches[0]).cloned()
    } else {
        None
    }
}

/// Compara dos valores del filtro del JOIN (SPEC-0108).
fn compare_join_values(
    operation: CompareOp,
    left: &ScalarValue,
    right: &ScalarValue,
) -> Result<bool, RuscaError> {
    if *left == ScalarValue::Null || *right == ScalarValue::Null {
        return Ok(false);
    }
    let ordering = compare_join_scalars(left, right);
    Ok(match operation {
        CompareOp::Eq => ordering == Ordering::Equal,
        CompareOp::NotEq => ordering != Ordering::Equal,
        CompareOp::Lt => ordering == Ordering::Less,
        CompareOp::LtEq => ordering != Ordering::Greater,
        CompareOp::Gt => ordering == Ordering::Greater,
        CompareOp::GtEq => ordering != Ordering::Less,
    })
}

/// Ordena dos escalares del JOIN (SPEC-0108).
fn compare_join_scalars(left: &ScalarValue, right: &ScalarValue) -> Ordering {
    match (left, right) {
        (ScalarValue::Int(first), ScalarValue::Int(second)) => first.cmp(second),
        (ScalarValue::Float(first), ScalarValue::Float(second)) => {
            first.partial_cmp(second).unwrap_or(Ordering::Less)
        }
        (ScalarValue::Int(number), ScalarValue::Float(other)) => (*number as f64)
            .partial_cmp(other)
            .unwrap_or(Ordering::Less),
        (ScalarValue::Float(other), ScalarValue::Int(number)) => other
            .partial_cmp(&(*number as f64))
            .unwrap_or(Ordering::Less),
        (ScalarValue::Text(first), ScalarValue::Text(second)) => first.cmp(second),
        (ScalarValue::Bool(first), ScalarValue::Bool(second)) => first.cmp(second),
        (ScalarValue::Null, _) => Ordering::Less,
        (_, ScalarValue::Null) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}
