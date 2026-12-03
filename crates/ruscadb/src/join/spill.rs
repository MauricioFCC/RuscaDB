//! Spill de hash join (SPEC-0218).
//!
//! Cuando el build side excede `max_memory_bytes`, el join se ejecuta en
//! particiones Grace: interior y exterior se escriben a temporales por hash de
//! la clave, y cada partición se procesa en memoria. Una partición sesgada que
//! sigue excediendo el presupuesto se resuelve con un nested-loop en streaming
//! (memoria O(1), tiempo O(n·m)).
//!
//! El directorio temporal se elimina con RAII incluso si la query falla.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ruscadb_core::{Record, RecordId, RuscaError};
use ruscadb_query::{JoinKind, Select};
use ruscadb_txn::Snapshot;

use super::{
    JoinKey, JoinSides, apply_join_filter_and_sort, join_key, join_value, keys_equal,
    merge_inner_only, merge_outer_only, merge_rows, project_all,
};
use crate::database::Database;
use crate::executor::{Row, is_visible};
use crate::heap::heap_for_each;

/// Contador de directorios temporales (nombres únicos por proceso).
static SPILL_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Directorio temporal RAII.
struct SpillDir {
    path: PathBuf,
}

impl SpillDir {
    /// Crea el directorio bajo `base` o en el temporal del sistema.
    fn new(base: Option<&Path>) -> Result<Self, RuscaError> {
        let mut path = base
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        path.push(format!(
            "ruscadb-join-{}-{}",
            std::process::id(),
            SPILL_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path)?;
        Ok(Self { path })
    }

    /// Ruta del directorio.
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SpillDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Ejecuta un `INNER`/`LEFT JOIN` con spill a disco.
///
/// Args:
///     database: Base abierta.
///     select: Consulta analizada.
///     join: Cláusula de join.
///     snapshot: Visibilidad fija.
///     sides: Tablas y columnas resueltas.
///     budget: Presupuesto de memoria del build side en bytes.
///
/// Returns:
///     Filas proyectadas (misma semántica que el camino en memoria).
///
/// Errors:
///     Errores de E/S/corrupción; el directorio temporal se limpia siempre.
pub(super) fn execute(
    database: &mut Database,
    select: &Select,
    join: &ruscadb_query::JoinClause,
    snapshot: &Snapshot,
    sides: &JoinSides,
    budget: usize,
) -> Result<Vec<Row>, RuscaError> {
    let budget = budget.max(1);
    let estimated = sides.inner.pages.len().saturating_mul(4096).max(1);
    let partitions = estimated.div_ceil(budget).clamp(2, 64);
    let spill = SpillDir::new(database.spill_dir.as_deref())?;
    let inner_paths: Vec<PathBuf> = (0..partitions)
        .map(|index| spill.path().join(format!("inner-{index}.bin")))
        .collect();
    let outer_paths: Vec<PathBuf> = (0..partitions)
        .map(|index| spill.path().join(format!("outer-{index}.bin")))
        .collect();

    let mut inner_writers = create_writers(&inner_paths)?;
    let mut outer_writers = create_writers(&outer_paths)?;
    heap_for_each(database, &sides.inner, |_locator, record| {
        if is_visible(snapshot, &record) {
            let key = join_key(&join_value(&sides.inner, &sides.inner_column, &record));
            let partition = key.as_ref().map_or(0, |key| partition_of(key, partitions));
            write_record(&mut inner_writers[partition], &record)?;
        }
        Ok(true)
    })?;
    heap_for_each(database, &sides.outer, |_locator, record| {
        if is_visible(snapshot, &record) {
            let key = join_key(&join_value(&sides.outer, &sides.outer_column, &record));
            let partition = key.as_ref().map_or(0, |key| partition_of(key, partitions));
            write_record(&mut outer_writers[partition], &record)?;
        }
        Ok(true)
    })?;
    drop(inner_writers);
    drop(outer_writers);

    let mut merged = Vec::new();
    for partition in 0..partitions {
        let inner_path = &inner_paths[partition];
        let inner_len = std::fs::metadata(inner_path)?.len();
        let inner_map = if inner_len > budget as u64 {
            None
        } else {
            Some(load_inner_map(
                inner_path,
                &sides.inner,
                &sides.inner_column,
            )?)
        };
        let mut visit_error = None;
        let mut inner_matched: HashSet<RecordId> = HashSet::new();
        for_each_record(&outer_paths[partition], |outer| {
            let key_value = join_value(&sides.outer, &sides.outer_column, outer);
            let key = join_key(&key_value);
            let mut matched = false;
            if let Some(map) = &inner_map {
                if let Some(key) = key.as_ref()
                    && let Some(candidates) = map.get(key)
                {
                    for inner in candidates {
                        merged.push(merge_rows(sides, outer, inner));
                        inner_matched.insert(inner.id);
                        matched = true;
                    }
                }
            } else if key.is_some() {
                // Skew: la partición no cabe; nested-loop en streaming.
                let mut scan_error = None;
                let result = for_each_record(inner_path, |inner| {
                    let candidate = join_value(&sides.inner, &sides.inner_column, inner);
                    if keys_equal(&key_value, &candidate) {
                        merged.push(merge_rows(sides, outer, inner));
                        inner_matched.insert(inner.id);
                        matched = true;
                    }
                    Ok(true)
                });
                if let Err(error) = result {
                    scan_error = Some(error);
                }
                if let Some(error) = scan_error {
                    visit_error = Some(error);
                    return Ok(false);
                }
            }
            if !matched && matches!(join.kind, JoinKind::Left | JoinKind::Full) {
                merged.push(merge_outer_only(sides, outer));
            }
            Ok(true)
        })?;
        if let Some(error) = visit_error {
            return Err(error);
        }
        if matches!(join.kind, JoinKind::Right | JoinKind::Full) {
            if let Some(map) = &inner_map {
                for inner in map.values().flatten() {
                    if !inner_matched.contains(&inner.id) {
                        merged.push(merge_inner_only(sides, inner));
                    }
                }
            } else {
                let mut emit_error = None;
                let result = for_each_record(inner_path, |inner| {
                    if !inner_matched.contains(&inner.id) {
                        merged.push(merge_inner_only(sides, inner));
                    }
                    Ok(true)
                });
                if let Err(error) = result {
                    emit_error = Some(error);
                }
                if let Some(error) = emit_error {
                    return Err(error);
                }
            }
        }
    }
    let merged = apply_join_filter_and_sort(&merged, select)?;
    project_all(sides, &merged, select)
}

/// Crea un `BufWriter` por ruta.
fn create_writers(paths: &[PathBuf]) -> Result<Vec<BufWriter<File>>, RuscaError> {
    paths
        .iter()
        .map(|path| {
            OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(path)
                .map(BufWriter::new)
                .map_err(RuscaError::Io)
        })
        .collect()
}

/// Escribe un registro con longitud prefijada (`u32 LE` + postcard).
fn write_record(writer: &mut BufWriter<File>, record: &Record) -> Result<(), RuscaError> {
    let bytes = postcard::to_allocvec(record)
        .map_err(|error| RuscaError::InvalidConfig(format!("spill serializar: {error}")))?;
    let length = u32::try_from(bytes.len()).map_err(|_| RuscaError::ResourceLimit {
        resource: "join_spill_record".to_string(),
        limit: u32::MAX as u64,
        actual: bytes.len() as u64,
    })?;
    writer.write_all(&length.to_le_bytes())?;
    writer.write_all(&bytes)?;
    Ok(())
}

/// Itera registros de un fichero de spill.
fn for_each_record(
    path: &Path,
    mut visit: impl FnMut(&Record) -> Result<bool, RuscaError>,
) -> Result<(), RuscaError> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    loop {
        let mut length = [0u8; 4];
        match reader.read_exact(&mut length) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(RuscaError::Io(error)),
        }
        let length = u32::from_le_bytes(length) as usize;
        let mut bytes = vec![0u8; length];
        reader.read_exact(&mut bytes)?;
        let record: Record = postcard::from_bytes(&bytes)
            .map_err(|error| RuscaError::InvalidConfig(format!("spill deserializar: {error}")))?;
        if !visit(&record)? {
            return Ok(());
        }
    }
}

/// Carga la partición interior en un hash map.
fn load_inner_map(
    path: &Path,
    table: &crate::catalog::TableDef,
    column: &str,
) -> Result<HashMap<JoinKey, Vec<Record>>, RuscaError> {
    let mut map: HashMap<JoinKey, Vec<Record>> = HashMap::new();
    for_each_record(path, |record| {
        if let Some(key) = join_key(&join_value(table, column, record)) {
            map.entry(key).or_default().push(record.clone());
        }
        Ok(true)
    })?;
    Ok(map)
}

/// Partición determinista por clave normalizada.
fn partition_of(key: &JoinKey, partitions: usize) -> usize {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    (hasher.finish() as usize) % partitions
}
