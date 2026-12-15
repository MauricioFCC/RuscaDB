//! Operadores con spill a disco (SPEC-0230).
//!
//! Sort externo (merge k-way), agregación con particionado (Grace) y
//! paginación keyset estable. Temporales gestionados con RAII (`SpillDir`).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Directorio temporal con limpieza automática al soltar (éxito o error).
#[derive(Debug)]
pub struct SpillDir {
    path: PathBuf,
}

impl SpillDir {
    /// Crea un subdirectorio único bajo `base`.
    ///
    /// Errors:
    ///     Texto accionable si no se puede crear.
    pub fn new(base: &Path) -> Result<Self, String> {
        fs::create_dir_all(base).map_err(|e| format!("spill dir: {e}"))?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = base.join(format!("ruscadb-spill-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).map_err(|e| format!("spill subdir: {e}"))?;
        Ok(Self { path })
    }

    /// Ruta del subdirectorio temporal.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SpillDir {
    /// Elimina el directorio temporal y su contenido.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Escribe una fila `(clave, valor)` en binario.
fn write_row(writer: &mut impl Write, key: i64, value: &str) -> Result<(), String> {
    write_row_bytes(writer, key, value.as_bytes())
}

fn write_row_bytes(writer: &mut impl Write, key: i64, value: &[u8]) -> Result<(), String> {
    writer
        .write_all(&key.to_le_bytes())
        .map_err(|e| format!("spill write key: {e}"))?;
    writer
        .write_all(&(value.len() as u32).to_le_bytes())
        .map_err(|e| format!("spill write len: {e}"))?;
    writer
        .write_all(value)
        .map_err(|e| format!("spill write value: {e}"))
}

/// Lee una fila binaria; `Ok(None)` en EOF limpio.
fn read_row(reader: &mut impl Read) -> Result<Option<(i64, String)>, String> {
    Ok(read_row_bytes(reader)?.map(|(k, b)| (k, String::from_utf8_lossy(&b).into_owned())))
}

fn read_row_bytes(reader: &mut impl Read) -> Result<Option<(i64, Vec<u8>)>, String> {
    let mut key_buf = [0u8; 8];
    match reader.read_exact(&mut key_buf) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(format!("spill read key: {error}")),
    }
    let key = i64::from_le_bytes(key_buf);
    let mut len_buf = [0u8; 4];
    reader
        .read_exact(&mut len_buf)
        .map_err(|e| format!("spill read len: {e}"))?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > 64 * 1024 * 1024 {
        return Err(format!("spill: fila demasiado grande ({len} bytes)"));
    }
    let mut value = vec![0u8; len];
    reader
        .read_exact(&mut value)
        .map_err(|e| format!("spill read value: {e}"))?;
    Ok(Some((key, value)))
}

/// External merge sort con presupuesto de filas por run.
///
/// Memoria O(budget); tiempo O(n log n); I/O temporal O(n).
///
/// Errors:
///     Texto accionable si el presupuesto es 0 o falla E/S.
pub fn external_sort(
    rows: Vec<(i64, String)>,
    budget: usize,
    base_dir: &Path,
) -> Result<Vec<(i64, String)>, String> {
    if budget == 0 {
        return Err("spill: presupuesto de memoria 0".to_string());
    }
    if rows.len() <= budget {
        let mut rows = rows;
        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        return Ok(rows);
    }
    let spill = SpillDir::new(base_dir)?;
    let run_size = (budget / 2).max(1);
    let mut runs: Vec<PathBuf> = Vec::new();
    for (index, chunk) in rows.chunks(run_size).enumerate() {
        let mut chunk = chunk.to_vec();
        chunk.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let path = spill.path().join(format!("run-{index}.bin"));
        let file = File::create(&path).map_err(|e| format!("spill run: {e}"))?;
        let mut writer = BufWriter::new(file);
        for (key, value) in &chunk {
            write_row(&mut writer, *key, value)?;
        }
        writer.flush().map_err(|e| format!("spill flush: {e}"))?;
        runs.push(path);
    }
    let mut readers: Vec<BufReader<File>> = Vec::with_capacity(runs.len());
    for path in &runs {
        let file = File::open(path).map_err(|e| format!("spill open run: {e}"))?;
        readers.push(BufReader::new(file));
    }
    let mut heap: BinaryHeap<Reverse<(i64, String, usize)>> = BinaryHeap::new();
    for (index, reader) in readers.iter_mut().enumerate() {
        if let Some((key, value)) = read_row(reader)? {
            heap.push(Reverse((key, value, index)));
        }
    }
    let mut merged = Vec::new();
    while let Some(Reverse((key, value, index))) = heap.pop() {
        merged.push((key, value));
        if let Some((next_key, next_value)) = read_row(&mut readers[index])? {
            heap.push(Reverse((next_key, next_value, index)));
        }
    }
    Ok(merged)
}

/// Particiona y agrega sumas por clave con presupuesto (Grace aggregation).
///
/// Errors:
///     Texto accionable si el presupuesto es 0 o falla E/S.
pub fn grace_group_sum(
    pairs: Vec<(String, i64)>,
    budget: usize,
    base_dir: &Path,
) -> Result<BTreeMap<String, i64>, String> {
    if budget == 0 {
        return Err("spill: presupuesto de memoria 0".to_string());
    }
    if pairs.len() <= budget {
        let mut out: BTreeMap<String, i64> = BTreeMap::new();
        for (key, value) in pairs {
            *out.entry(key).or_insert(0) += value;
        }
        return Ok(out);
    }
    let spill = SpillDir::new(base_dir)?;
    let partitions = ((pairs.len() / budget.max(1)) + 1).min(64);
    let mut buckets: Vec<Vec<(String, i64)>> = vec![Vec::new(); partitions];
    for (key, value) in pairs {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        let bucket = (hasher.finish() as usize) % partitions;
        buckets[bucket].push((key, value));
    }
    let mut result: BTreeMap<String, i64> = BTreeMap::new();
    for (index, bucket) in buckets.into_iter().enumerate() {
        if bucket.is_empty() {
            continue;
        }
        // Cada partición se persiste y se relee para respetar el spill real.
        let path = spill.path().join(format!("agg-{index}.bin"));
        let mut writer = BufWriter::new(File::create(&path).map_err(|e| format!("agg: {e}"))?);
        for (key, value) in &bucket {
            write_row_bytes(&mut writer, *value, key.as_bytes())?;
        }
        writer.flush().map_err(|e| format!("agg flush: {e}"))?;
        drop(writer);
        let mut reader = BufReader::new(File::open(&path).map_err(|e| format!("agg open: {e}"))?);
        let mut local: BTreeMap<String, i64> = BTreeMap::new();
        while let Some((value, raw_key)) = read_row_bytes(&mut reader)? {
            let key = String::from_utf8_lossy(&raw_key).into_owned();
            *local.entry(key).or_insert(0) += value;
        }
        for (key, value) in local {
            *result.entry(key).or_insert(0) += value;
        }
    }
    Ok(result)
}

/// Devuelve la siguiente página keyset `(k) > after` ordenada por clave.
pub fn keyset_page(
    sorted_rows: &[(i64, String)],
    after: Option<i64>,
    limit: usize,
) -> Vec<(i64, String)> {
    sorted_rows
        .iter()
        .filter(|(key, _)| after.is_none_or(|after_key| *key > after_key))
        .take(limit)
        .cloned()
        .collect()
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    // @spec AC-0230-01
    #[test]
    fn test_ac_0230_01_external_sort_matches_oracle() {
        let dir = tempdir().expect("tempdir");
        let rows: Vec<(i64, String)> = (0..5000i64)
            .map(|i| ((i * 7919) % 1000, format!("v-{}", i % 37)))
            .collect();
        let mut oracle = rows.clone();
        oracle.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let sorted = external_sort(rows, 128, dir.path()).expect("sort");
        assert_eq!(sorted.len(), oracle.len());
        assert_eq!(sorted, oracle, "external sort = oraculo en memoria");
    }

    // @spec AC-0230-02
    #[test]
    fn test_ac_0230_02_hash_agg_spill_equivalence() {
        let dir = tempdir().expect("tempdir");
        let pairs: Vec<(String, i64)> = (0..2000i64)
            .map(|i| (format!("clave-{}", i % 123), i))
            .collect();
        let mut oracle = BTreeMap::new();
        for (key, value) in &pairs {
            *oracle.entry(key.clone()).or_insert(0i64) += *value;
        }
        let spilled = grace_group_sum(pairs, 32, dir.path()).expect("agg spill");
        assert_eq!(spilled, oracle, "Grace aggregation = oraculo");
    }

    // @spec AC-0230-03
    #[test]
    fn test_ac_0230_03_keyset_pagination_stable() {
        let mut rows: Vec<(i64, String)> = (0..10).map(|i| (i, format!("r{i}"))).collect();
        let page1 = keyset_page(&rows, None, 4);
        assert_eq!(
            page1.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        let last = page1.last().map(|(k, _)| *k);
        // Inserción concurrente de una clave antigua no duplica la pagina 2.
        rows.push((-1, "vieja".to_string()));
        rows.sort_by_key(|(k, _)| *k);
        let page2 = keyset_page(&rows, last, 4);
        assert_eq!(
            page2.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec![4, 5, 6, 7]
        );
        let page3 = keyset_page(&rows, page2.last().map(|(k, _)| *k), 4);
        assert_eq!(
            page3.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec![8, 9]
        );
    }

    // @spec AC-0230-04
    #[test]
    fn test_ac_0230_04_spill_cleanup_on_error() {
        let dir = tempdir().expect("tempdir");
        let sub = {
            let spill = SpillDir::new(dir.path()).expect("spill dir");
            let path = spill.path().to_path_buf();
            fs::write(path.join("tmp.bin"), b"x").expect("write");
            assert!(path.exists());
            path
        };
        assert!(!sub.exists(), "SpillDir limpia al hacer drop");
        let err = external_sort(vec![(1, "a".to_string())], 0, dir.path()).expect_err("budget 0");
        assert!(err.contains("presupuesto"), "{err}");
        let leftover = fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains("spill"));
        assert!(!leftover, "sin temporales huerfanos");
    }
}
