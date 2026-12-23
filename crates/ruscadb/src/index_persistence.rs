//! Persistencia incremental de índices derivados (SPEC-0235).
//!
//! Segmentos inmutables con checksum FNV-1a, tombstones y consolidación por
//! segmento afectado. Reopen carga O(segmentos) sin reconstruir desde filas.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"RSEG";

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Segmento de índice con entradas y tombstones.
#[derive(Debug, Clone, Default)]
pub struct IndexSegment {
    /// Entradas `(id, bytes)` vivas o tombstoneables.
    pub entries: Vec<(u64, Vec<u8>)>,
    /// Ids marcados como borrados.
    pub tombstones: BTreeSet<u64>,
}

/// Almacén de segmentos de índice respaldado por disco.
#[derive(Debug)]
pub struct IndexPersistence {
    dir: PathBuf,
    segments: Vec<IndexSegment>,
    full_rebuilds: u32,
}

impl IndexPersistence {
    /// Crea un almacén vacío en `dir`.
    pub fn new(dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|e| format!("index dir: {e}"))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            segments: Vec::new(),
            full_rebuilds: 0,
        })
    }

    /// Añade un segmento inmutable y lo persiste con checksum.
    pub fn add_segment(&mut self, entries: Vec<(u64, Vec<u8>)>) -> Result<(), String> {
        let segment = IndexSegment {
            entries,
            tombstones: BTreeSet::new(),
        };
        let id = self.segments.len();
        write_segment(&self.dir.join(format!("seg-{id}.bin")), &segment)?;
        self.segments.push(segment);
        Ok(())
    }

    /// Carga los segmentos persistidos (O(segmentos)).
    pub fn load(dir: &Path) -> Result<Self, String> {
        let mut paths: Vec<PathBuf> = fs::read_dir(dir)
            .map_err(|e| format!("index dir: {e}"))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("seg-") && name.ends_with(".bin"))
            })
            .collect();
        paths.sort();
        let mut segments = Vec::new();
        for path in paths {
            segments.push(read_segment(&path)?);
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            segments,
            full_rebuilds: 0,
        })
    }

    /// Marca ids como borrados (tombstones) y consolida solo los segmentos
    /// afectados; si un fichero está corrupto, reconstruye desde `rows`.
    pub fn reap_incremental(
        &mut self,
        deleted: &[u64],
        rows: &[(u64, Vec<u8>)],
    ) -> Result<(), String> {
        let deleted_set: BTreeSet<u64> = deleted.iter().copied().collect();
        let mut dirty = false;
        for segment in &mut self.segments {
            if segment
                .entries
                .iter()
                .any(|(id, _)| deleted_set.contains(id))
            {
                for id in deleted {
                    segment.tombstones.insert(*id);
                }
                dirty = true;
            }
        }
        if !dirty {
            return Ok(());
        }
        // Consolidación incremental: solo segmentos con tombstones > 50%.
        for index in 0..self.segments.len() {
            let segment = &mut self.segments[index];
            let before = segment.entries.len();
            if before == 0 {
                continue;
            }
            segment
                .entries
                .retain(|(id, _)| !segment.tombstones.contains(id));
            segment.tombstones.clear();
            if segment.entries.len() * 2 < before {
                write_segment(&self.dir.join(format!("seg-{index}.bin")), segment)?;
            }
        }
        // Verifica checksums: si un segmento quedó corrupto, rebuild completo.
        let mut corrupt = false;
        for (index, _) in self.segments.iter().enumerate() {
            if read_segment(&self.dir.join(format!("seg-{index}.bin"))).is_err() {
                corrupt = true;
                break;
            }
        }
        if corrupt {
            self.rebuild_from_rows(rows)?;
        }
        Ok(())
    }

    /// Reconstrucción completa desde filas vivas (fallback de reparación).
    pub fn rebuild_from_rows(&mut self, rows: &[(u64, Vec<u8>)]) -> Result<(), String> {
        let entries = fs::read_dir(&self.dir)
            .map_err(|e| format!("index dir: {e}"))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("seg-"))
            })
            .collect::<Vec<_>>();
        for path in entries {
            let _ = fs::remove_file(path);
        }
        self.segments.clear();
        self.full_rebuilds += 1;
        self.add_segment(rows.to_vec())
    }

    /// Abre un almacén; si hay corrupción reconstruye desde `rows`.
    pub fn open_or_rebuild(dir: &Path, rows: &[(u64, Vec<u8>)]) -> Result<Self, String> {
        match Self::load(dir) {
            Ok(store) => Ok(store),
            Err(_) => {
                let mut store = Self::new(dir)?;
                store.rebuild_from_rows(rows)?;
                Ok(store)
            }
        }
    }

    /// Entradas vivas totales.
    pub fn live_entries(&self) -> Vec<(u64, Vec<u8>)> {
        self.segments
            .iter()
            .flat_map(|segment| {
                segment
                    .entries
                    .iter()
                    .filter(|(id, _)| !segment.tombstones.contains(id))
                    .cloned()
            })
            .collect()
    }

    /// Número de segmentos cargados.
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    /// Reconstrucciones completas ejecutadas.
    pub fn full_rebuilds(&self) -> u32 {
        self.full_rebuilds
    }
}

fn write_segment(path: &Path, segment: &IndexSegment) -> Result<(), String> {
    let mut body = Vec::new();
    body.extend_from_slice(&(segment.entries.len() as u32).to_le_bytes());
    for (id, bytes) in &segment.entries {
        body.extend_from_slice(&id.to_le_bytes());
        body.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        body.extend_from_slice(bytes);
    }
    body.extend_from_slice(&(segment.tombstones.len() as u32).to_le_bytes());
    for id in &segment.tombstones {
        body.extend_from_slice(&id.to_le_bytes());
    }
    let checksum = fnv1a(&body);
    let mut file = File::create(path).map_err(|e| format!("segment create: {e}"))?;
    file.write_all(MAGIC)
        .and_then(|_| file.write_all(&(body.len() as u32).to_le_bytes()))
        .and_then(|_| file.write_all(&body))
        .and_then(|_| file.write_all(&checksum.to_le_bytes()))
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("segment write: {e}"))
}

fn read_segment(path: &Path) -> Result<IndexSegment, String> {
    let bytes = fs::read(path).map_err(|e| format!("segment read: {e}"))?;
    if bytes.len() < 16 || &bytes[..4] != MAGIC {
        return Err("segment: magic invalido".to_string());
    }
    let len = u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| "len")?) as usize;
    if bytes.len() != 8 + len + 8 {
        return Err("segment: longitud invalida".to_string());
    }
    let body = &bytes[8..8 + len];
    let stored = u64::from_le_bytes(bytes[8 + len..].try_into().map_err(|_| "checksum")?);
    if fnv1a(body) != stored {
        return Err("segment: checksum invalido".to_string());
    }
    let mut offset = 0usize;
    let count = u32::from_le_bytes(body[..4].try_into().map_err(|_| "count")?) as usize;
    offset += 4;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let id = u64::from_le_bytes(
            body.get(offset..offset + 8)
                .ok_or("segment: id truncado")?
                .try_into()
                .map_err(|_| "id")?,
        );
        offset += 8;
        let blen = u32::from_le_bytes(
            body.get(offset..offset + 4)
                .ok_or("segment: blen truncado")?
                .try_into()
                .map_err(|_| "blen")?,
        ) as usize;
        offset += 4;
        let data = body
            .get(offset..offset + blen)
            .ok_or("segment: bytes truncados")?
            .to_vec();
        offset += blen;
        entries.push((id, data));
    }
    let tomb_count = u32::from_le_bytes(
        body.get(offset..offset + 4)
            .ok_or("segment: tomb count")?
            .try_into()
            .map_err(|_| "tomb")?,
    ) as usize;
    offset += 4;
    let mut tombstones = BTreeSet::new();
    for _ in 0..tomb_count {
        let id = u64::from_le_bytes(
            body.get(offset..offset + 8)
                .ok_or("segment: tomb id")?
                .try_into()
                .map_err(|_| "tomb id")?,
        );
        offset += 8;
        tombstones.insert(id);
    }
    if offset != body.len() {
        return Err("segment: bytes sobrantes".to_string());
    }
    Ok(IndexSegment {
        entries,
        tombstones,
    })
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    // @spec AC-0235-01
    #[test]
    fn test_ac_0235_01_reopen_loads_persisted_indexes() {
        let dir = tempdir().expect("tempdir");
        let index_dir = dir.path().join("idx");
        let rows: Vec<(u64, Vec<u8>)> = (0..100u64)
            .map(|i| (i, format!("v{i}").into_bytes()))
            .collect();
        {
            let mut store = IndexPersistence::new(&index_dir).expect("new");
            for chunk in rows.chunks(25) {
                store.add_segment(chunk.to_vec()).expect("add");
            }
        }
        let loaded = IndexPersistence::load(&index_dir).expect("load");
        assert_eq!(loaded.segment_count(), 4);
        assert_eq!(loaded.full_rebuilds(), 0);
        assert_eq!(loaded.live_entries(), rows);
    }

    // @spec AC-0235-02
    #[test]
    fn test_ac_0235_02_reap_incremental_no_rebuild() {
        let dir = tempdir().expect("tempdir");
        let index_dir = dir.path().join("idx2");
        let rows: Vec<(u64, Vec<u8>)> = (0..20u64)
            .map(|i| (i, format!("v{i}").into_bytes()))
            .collect();
        let mut store = IndexPersistence::new(&index_dir).expect("new");
        store.add_segment(rows[..10].to_vec()).expect("seg1");
        store.add_segment(rows[10..].to_vec()).expect("seg2");
        store
            .reap_incremental(&[0, 1, 2, 10, 11], &rows)
            .expect("reap");
        assert_eq!(store.full_rebuilds(), 0, "sin rebuild completo");
        let live: BTreeSet<u64> = store.live_entries().into_iter().map(|(id, _)| id).collect();
        assert_eq!(live.len(), 15);
        assert!(!live.contains(&0) && !live.contains(&10));
    }

    // @spec AC-0235-03
    #[test]
    fn test_ac_0235_03_corrupt_segment_rebuild() {
        let dir = tempdir().expect("tempdir");
        let index_dir = dir.path().join("idx3");
        let rows: Vec<(u64, Vec<u8>)> = (0..5u64)
            .map(|i| (i, format!("v{i}").into_bytes()))
            .collect();
        {
            let mut store = IndexPersistence::new(&index_dir).expect("new");
            store.add_segment(rows.clone()).expect("seg");
        }
        fs::write(index_dir.join("seg-0.bin"), b"corrupto").expect("corrupt");
        let store = IndexPersistence::open_or_rebuild(&index_dir, &rows).expect("rebuild");
        assert!(store.full_rebuilds() >= 1);
        assert_eq!(store.live_entries(), rows);
    }
}
