//! Engine columnar Arrow (SPEC-0124): almacenamiento columnar con Apache Arrow.

#[cfg(feature = "arrow-columnar")]
use arrow::array::{Array, ArrayRef, BooleanArray, Float64Array, Int64Array, StringArray};
#[cfg(feature = "arrow-columnar")]
use arrow::datatypes::{DataType, Field, Schema};
#[cfg(feature = "arrow-columnar")]
use arrow::record_batch::RecordBatch;
#[cfg(feature = "arrow-columnar")]
use std::sync::Arc;

/// Tipo de columna Arrow.
#[cfg(feature = "arrow-columnar")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ArrowColumnType {
    /// Entero de 64 bits.
    Int64,
    /// Flotante de 64 bits.
    Float64,
    /// Texto UTF-8.
    Utf8,
}

/// Tabla columnar Arrow en memoria.
#[cfg(feature = "arrow-columnar")]
#[derive(Debug)]
pub struct ArrowColumnarTable {
    schema: Arc<Schema>,
    column_types: Vec<ArrowColumnType>,
    rows: Vec<Vec<String>>,
    batches: Vec<RecordBatch>,
}

#[cfg(feature = "arrow-columnar")]
impl ArrowColumnarTable {
    /// Crea una tabla columnar Arrow con las columnas dadas.
    pub fn new(columns: Vec<(String, ArrowColumnType)>) -> Self {
        let fields: Vec<Field> = columns
            .iter()
            .map(|(name, ct)| {
                let dt = match ct {
                    ArrowColumnType::Int64 => DataType::Int64,
                    ArrowColumnType::Float64 => DataType::Float64,
                    ArrowColumnType::Utf8 => DataType::Utf8,
                };
                Field::new(name, dt, true)
            })
            .collect();
        let schema = Arc::new(Schema::new(fields));
        let column_types = columns.iter().map(|(_, ct)| *ct).collect();
        Self {
            schema,
            column_types,
            rows: Vec::new(),
            batches: Vec::new(),
        }
    }

    /// Número de columnas.
    pub fn num_columns(&self) -> usize {
        self.schema.fields().len()
    }

    /// Número de filas (pendientes + en batches).
    pub fn num_rows(&self) -> usize {
        let batch_rows: usize = self.batches.iter().map(|b| b.num_rows()).sum();
        batch_rows + self.rows.len()
    }

    /// Añade una fila (strings, se convierten según el tipo de columna).
    pub fn append_row(&mut self, values: Vec<String>) {
        self.rows.push(values);
    }

    /// Finaliza las filas pendientes en un RecordBatch.
    pub fn flush(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        let mut columns: Vec<ArrayRef> = Vec::new();
        for (col_idx, ct) in self.column_types.iter().enumerate() {
            match ct {
                ArrowColumnType::Int64 => {
                    let vals: Vec<i64> = self
                        .rows
                        .iter()
                        .map(|r| r.get(col_idx).and_then(|s| s.parse().ok()).unwrap_or(0))
                        .collect();
                    columns.push(Arc::new(Int64Array::from(vals)));
                }
                ArrowColumnType::Float64 => {
                    let vals: Vec<f64> = self
                        .rows
                        .iter()
                        .map(|r| r.get(col_idx).and_then(|s| s.parse().ok()).unwrap_or(0.0))
                        .collect();
                    columns.push(Arc::new(Float64Array::from(vals)));
                }
                ArrowColumnType::Utf8 => {
                    let vals: Vec<&str> = self
                        .rows
                        .iter()
                        .map(|r| r.get(col_idx).map(|s| s.as_str()).unwrap_or(""))
                        .collect();
                    columns.push(Arc::new(StringArray::from(vals)));
                }
            }
        }
        if let Ok(batch) = RecordBatch::try_new(self.schema.clone(), columns) {
            self.batches.push(batch);
        }
        self.rows.clear();
    }

    /// Escanea todas las filas como vectores de strings.
    pub fn scan(&self) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        for batch in &self.batches {
            for row in 0..batch.num_rows() {
                let mut r = Vec::new();
                for col in 0..batch.num_columns() {
                    let arr = batch.column(col);
                    if let Some(a) = arr.as_any().downcast_ref::<Int64Array>() {
                        r.push(a.value(row).to_string());
                    } else if let Some(a) = arr.as_any().downcast_ref::<Float64Array>() {
                        r.push(a.value(row).to_string());
                    } else if let Some(a) = arr.as_any().downcast_ref::<StringArray>() {
                        r.push(a.value(row).to_string());
                    } else {
                        r.push("NULL".to_string());
                    }
                }
                out.push(r);
            }
        }
        // Pending rows
        for row in &self.rows {
            out.push(row.clone());
        }
        out
    }

    /// Número de batches.
    pub fn num_batches(&self) -> usize {
        self.batches.len()
    }
}

#[cfg(feature = "arrow-columnar")]
use crate::catalog::{Catalog, ColumnDef, ColumnType};
#[cfg(feature = "arrow-columnar")]
use crate::database::Database;
#[cfg(feature = "arrow-columnar")]
#[cfg(feature = "arrow-columnar")]
use arrow::ipc::reader::{FileReader, StreamReader};
#[cfg(feature = "arrow-columnar")]
use ruscadb_core::{EdgeSet, Record, RecordId, RecordMeta, RuscaError, ScalarMap, ScalarValue};
#[cfg(feature = "arrow-columnar")]
use std::io::Cursor;

#[cfg(feature = "arrow-columnar")]
impl Database {
    /// Inserta un `RecordBatch` de Arrow en una tabla relacional.
    ///
    /// Mapea las columnas del batch al esquema de la tabla por nombre y tipo
    /// (`Int64`, `Float64`, `Utf8`, `Boolean`), reutiliza
    /// [`Database::insert_many`] (un commit y un build por lote) y conserva
    /// `NULL` de Arrow como `ScalarValue::Null`.
    ///
    /// Args:
    ///     table: Tabla destino.
    ///     batch: Lote Arrow con una columna por columna de la tabla.
    ///
    /// Returns:
    ///     Los `RecordId` insertados, en orden de fila.
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] si la tabla no existe;
    ///     [`RuscaError::ColumnNotFound`] si falta una columna del esquema;
    ///     [`RuscaError::TypeMismatch`] si el tipo Arrow no encaja.
    pub fn insert_arrow_batch(
        &mut self,
        table: &str,
        batch: &RecordBatch,
    ) -> Result<Vec<RecordId>, RuscaError> {
        let catalog = Catalog::load(self)?;
        let definition = catalog.get(table)?.clone();
        if let Some(limit) = self.memory_budget() {
            let estimated = batch
                .num_rows()
                .saturating_mul(definition.columns.len().max(1))
                .saturating_mul(64);
            if estimated > limit {
                return Err(RuscaError::ResourceLimit {
                    resource: "arrow_batch_staging".to_string(),
                    limit: limit as u64,
                    actual: estimated as u64,
                });
            }
        }
        let schema = batch.schema();
        let mut records = Vec::with_capacity(batch.num_rows());
        for row in 0..batch.num_rows() {
            let mut scalars = ScalarMap::default();
            for column in &definition.columns {
                let index =
                    schema
                        .index_of(&column.name)
                        .map_err(|_| RuscaError::ColumnNotFound {
                            column: column.name.clone(),
                        })?;
                let value = arrow_value(batch.column(index), row, column)?;
                scalars.insert(column.name.clone(), value);
            }
            records.push(Record {
                id: RecordId::new(),
                scalars,
                doc: None,
                edges: EdgeSet::default(),
                vector: None,
                blob: None,
                meta: RecordMeta::default(),
            });
        }
        self.insert_many(table, records)
    }
}

#[cfg(feature = "arrow-columnar")]
impl Database {
    /// Inserta un stream/file IPC de Arrow de forma atómica.
    ///
    /// Acepta el formato *stream* o *file* de Arrow IPC, procesa cada
    /// `RecordBatch` con [`Self::insert_arrow_batch`] dentro de una única
    /// transacción y hace rollback completo si un lote falla (SPEC-0212).
    ///
    /// Args:
    ///     table: Tabla destino.
    ///     bytes: Contenido IPC de Arrow.
    ///
    /// Returns:
    ///     Número de filas insertadas.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el IPC no decodifica;
    ///     las de [`Self::insert_arrow_batch`].
    pub fn insert_arrow_ipc(&mut self, table: &str, bytes: &[u8]) -> Result<usize, RuscaError> {
        let file = FileReader::try_new(Cursor::new(bytes), None);
        let mut batches: Box<dyn Iterator<Item = Result<RecordBatch, arrow::error::ArrowError>>> =
            match file {
                Ok(reader) => Box::new(reader),
                Err(_) => Box::new(
                    StreamReader::try_new(Cursor::new(bytes), None).map_err(|error| {
                        RuscaError::InvalidConfig(format!("arrow ipc: {error}"))
                    })?,
                ),
            };
        let had_tx = self.active_tx.is_some();
        if !had_tx {
            self.begin();
        }
        let mut inserted = 0usize;
        for batch in batches.by_ref() {
            let batch = match batch {
                Ok(batch) => batch,
                Err(error) => {
                    let _ = self.rollback();
                    return Err(RuscaError::InvalidConfig(format!("arrow ipc: {error}")));
                }
            };
            match self.insert_arrow_batch(table, &batch) {
                Ok(ids) => inserted += ids.len(),
                Err(error) => {
                    let _ = self.rollback();
                    return Err(error);
                }
            }
        }
        if !had_tx {
            self.commit()?;
        }
        Ok(inserted)
    }
}

/// Convierte una celda Arrow al `ScalarValue` del esquema relacional.
#[cfg(feature = "arrow-columnar")]
fn arrow_value(
    array: &ArrayRef,
    row: usize,
    column: &ColumnDef,
) -> Result<ScalarValue, RuscaError> {
    if array.is_null(row) {
        return Ok(ScalarValue::Null);
    }
    let mismatch = || RuscaError::TypeMismatch {
        message: format!(
            "columna '{}' (Arrow) no encaja con el tipo relacional {:?}",
            column.name, column.col_type
        ),
    };
    match column.col_type {
        ColumnType::Int => array
            .as_any()
            .downcast_ref::<Int64Array>()
            .map(|values| ScalarValue::Int(values.value(row)))
            .ok_or_else(mismatch),
        ColumnType::Float => array
            .as_any()
            .downcast_ref::<Float64Array>()
            .map(|values| ScalarValue::Float(values.value(row)))
            .ok_or_else(mismatch),
        ColumnType::Text => array
            .as_any()
            .downcast_ref::<StringArray>()
            .map(|values| ScalarValue::Text(values.value(row).to_string()))
            .ok_or_else(mismatch),
        ColumnType::Bool => array
            .as_any()
            .downcast_ref::<BooleanArray>()
            .map(|values| ScalarValue::Bool(values.value(row)))
            .ok_or_else(mismatch),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // @spec AC-0124-01
    fn test_ac_0124_01_arrow_append_scan() {
        let mut table = ArrowColumnarTable::new(vec![
            ("id".to_string(), ArrowColumnType::Int64),
            ("name".to_string(), ArrowColumnType::Utf8),
        ]);
        table.append_row(vec!["1".to_string(), "alice".to_string()]);
        table.append_row(vec!["2".to_string(), "bob".to_string()]);
        assert_eq!(table.num_rows(), 2);
        table.flush();
        assert_eq!(table.num_batches(), 1);
        let scanned = table.scan();
        assert_eq!(scanned.len(), 2);
        assert_eq!(scanned[0], vec!["1", "alice"]);
    }
}
