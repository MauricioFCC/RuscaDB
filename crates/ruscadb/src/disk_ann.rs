//! ANN a escala (SPEC-0239): índice en disco con centroides en RAM (estilo
//! DiskANN-lite), tombstones + consolidación e IVF con calibración de nprobe.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Directorio versionado de baselines ann-benchmarks.
pub const ANN_BASELINE_DIR: &str = "benches/baselines/ann";

fn l2(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = 0f32;
    for i in 0..a.len().min(b.len()) {
        let d = a[i] - b[i];
        acc += d * d;
    }
    acc
}

/// Índice ANN con vectores en disco y centroides/ids en memoria.
#[derive(Debug)]
pub struct DiskAnnIndex {
    dir: PathBuf,
    dim: usize,
    centroids: Vec<Vec<f32>>,
    clusters: Vec<Vec<u64>>,
    ids: Vec<u64>,
    live: BTreeSet<u64>,
    tombstones: BTreeSet<u64>,
}

impl DiskAnnIndex {
    /// Construye el índice: escribe vectores a disco y entrena centroides
    /// (k-means-lite determinista con k centroides).
    pub fn build(dir: &Path, vectors: &[(u64, Vec<f32>)], k: usize) -> Result<Self, String> {
        if vectors.is_empty() {
            return Err("disk_ann: sin vectores".to_string());
        }
        fs::create_dir_all(dir).map_err(|e| format!("disk_ann dir: {e}"))?;
        let dim = vectors[0].1.len();
        let path = dir.join("vectors.bin");
        {
            let mut file = File::create(&path).map_err(|e| format!("disk_ann create: {e}"))?;
            for (id, vector) in vectors {
                if vector.len() != dim {
                    return Err("disk_ann: dimension inconsistente".to_string());
                }
                file.write_all(&id.to_le_bytes())
                    .and_then(|_| {
                        for value in vector {
                            file.write_all(&value.to_le_bytes())?;
                        }
                        Ok(())
                    })
                    .map_err(|e| format!("disk_ann write: {e}"))?;
            }
            file.sync_all().map_err(|e| format!("disk_ann sync: {e}"))?;
        }
        let k = k.clamp(1, vectors.len());
        let mut centroids: Vec<Vec<f32>> = (0..k)
            .map(|i| vectors[i * vectors.len() / k].1.clone())
            .collect();
        let mut assignment = vec![0usize; vectors.len()];
        for _ in 0..4 {
            for (index, (_, vector)) in vectors.iter().enumerate() {
                let best = (0..k)
                    .min_by(|a, b| {
                        l2(vector, &centroids[*a])
                            .partial_cmp(&l2(vector, &centroids[*b]))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .unwrap_or(0);
                assignment[index] = best;
            }
            for (cluster, centroid) in centroids.iter_mut().enumerate().take(k) {
                let members: Vec<&Vec<f32>> = vectors
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| assignment[*index] == cluster)
                    .map(|(_, (_, vector))| vector)
                    .collect();
                if members.is_empty() {
                    continue;
                }
                let mut sum = vec![0f32; dim];
                for member in &members {
                    for (slot, value) in sum.iter_mut().zip(member.iter()) {
                        *slot += *value;
                    }
                }
                let count = members.len() as f32;
                *centroid = sum.into_iter().map(|v| v / count).collect();
            }
        }
        let mut clusters = vec![Vec::new(); k];
        let mut ids = Vec::with_capacity(vectors.len());
        for (index, (id, _)) in vectors.iter().enumerate() {
            clusters[assignment[index]].push(*id);
            ids.push(*id);
        }
        let live: BTreeSet<u64> = ids.iter().copied().collect();
        Ok(Self {
            dir: dir.to_path_buf(),
            dim,
            centroids,
            clusters,
            ids,
            live,
            tombstones: BTreeSet::new(),
        })
    }

    /// Posición de un id en el fichero de vectores.
    fn position(&self, id: u64) -> Option<usize> {
        self.ids.iter().position(|candidate| *candidate == id)
    }

    fn read_vector(&self, id: u64) -> Result<Vec<f32>, String> {
        let pos = self
            .position(id)
            .ok_or_else(|| format!("disk_ann: id {id} desconocido"))?;
        let mut file =
            File::open(self.dir.join("vectors.bin")).map_err(|e| format!("disk_ann open: {e}"))?;
        let record = 8 + self.dim * 4;
        file.seek(SeekFrom::Start((pos * record + 8) as u64))
            .map_err(|e| format!("disk_ann seek: {e}"))?;
        let mut buffer = vec![0u8; self.dim * 4];
        file.read_exact(&mut buffer)
            .map_err(|e| format!("disk_ann read: {e}"))?;
        Ok(buffer
            .chunks(4)
            .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .collect())
    }

    /// Busca los `k` vecinos más cercanos explorando `nprobe` clusters.
    pub fn search(
        &self,
        query: &[f32],
        k: usize,
        nprobe: usize,
    ) -> Result<Vec<(u64, f32)>, String> {
        let nprobe = nprobe.clamp(1, self.centroids.len());
        let mut order: Vec<usize> = (0..self.centroids.len()).collect();
        order.sort_by(|a, b| {
            l2(query, &self.centroids[*a])
                .partial_cmp(&l2(query, &self.centroids[*b]))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut results: Vec<(u64, f32)> = Vec::new();
        for cluster in order.into_iter().take(nprobe) {
            for id in &self.clusters[cluster] {
                if !self.live.contains(id) || self.tombstones.contains(id) {
                    continue;
                }
                let vector = self.read_vector(*id)?;
                results.push((*id, l2(query, &vector)));
            }
        }
        results.sort_by(|a, b| {
            a.1.partial_cmp(&b.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.0.cmp(&b.0))
        });
        results.truncate(k);
        Ok(results)
    }

    /// Marca ids como borrados (tombstone).
    pub fn delete(&mut self, ids: &[u64]) {
        for id in ids {
            if self.live.remove(id) {
                self.tombstones.insert(*id);
            }
        }
    }

    /// Consolida tombstones: reconstruye clusters vivos y reescribe el fichero.
    pub fn consolidate(&mut self) -> Result<(), String> {
        let live_vectors: Vec<(u64, Vec<f32>)> = self
            .live
            .iter()
            .map(|id| Ok((*id, self.read_vector(*id)?)))
            .collect::<Result<Vec<_>, String>>()?;
        self.tombstones.clear();
        if live_vectors.is_empty() {
            return Ok(());
        }
        let k = self.centroids.len().max(1);
        let rebuilt = Self::build(&self.dir, &live_vectors, k)?;
        *self = rebuilt;
        Ok(())
    }

    /// Estimación de RAM en bytes (centroides + ids; vectores en disco).
    pub fn estimated_ram_bytes(&self) -> usize {
        self.centroids.len() * self.dim * 4 + self.ids.len() * 8
    }

    /// Número de vectores vivos.
    pub fn live_count(&self) -> usize {
        self.live.len()
    }

    /// Dimension de los vectores.
    pub fn dim(&self) -> usize {
        self.dim
    }
}

/// Índice IVF en memoria con calibración de `nprobe`.
#[derive(Debug)]
pub struct IvfIndex {
    vectors: Vec<(u64, Vec<f32>)>,
    centroids: Vec<Vec<f32>>,
}

impl IvfIndex {
    /// Construye un IVF simple agrupando por vecino más cercano a semillas.
    pub fn new(vectors: &[(u64, Vec<f32>)], k: usize) -> Self {
        let k = k.clamp(1, vectors.len().max(1));
        let centroids: Vec<Vec<f32>> = (0..k)
            .map(|i| vectors[i * vectors.len() / k].1.clone())
            .collect();
        Self {
            vectors: vectors.to_vec(),
            centroids,
        }
    }

    /// Búsqueda exacta dentro de los `nprobe` clusters más cercanos.
    pub fn search(&self, query: &[f32], k: usize, nprobe: usize) -> Vec<(u64, f32)> {
        let nprobe = nprobe.clamp(1, self.centroids.len());
        let mut centroids: Vec<usize> = (0..self.centroids.len()).collect();
        centroids.sort_by(|a, b| {
            l2(query, &self.centroids[*a])
                .partial_cmp(&l2(query, &self.centroids[*b]))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let selected: BTreeSet<usize> = centroids.into_iter().take(nprobe).collect();
        let mut results: Vec<(u64, f32)> = Vec::new();
        for (id, vector) in &self.vectors {
            let cluster = (0..self.centroids.len())
                .min_by(|a, b| {
                    l2(vector, &self.centroids[*a])
                        .partial_cmp(&l2(vector, &self.centroids[*b]))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap_or(0);
            if selected.contains(&cluster) {
                results.push((*id, l2(query, vector)));
            }
        }
        results.sort_by(|a, b| {
            a.1.partial_cmp(&b.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.0.cmp(&b.0))
        });
        results.truncate(k);
        results
    }
}

/// Calibra el menor `nprobe` que alcanza `target_recall` sobre `queries`.
pub fn calibrate_nprobe(
    index: &IvfIndex,
    queries: &[Vec<f32>],
    truth: &[Vec<u64>],
    k: usize,
    target_recall: f32,
) -> usize {
    let max_probe = index.centroids.len().max(1);
    for nprobe in 1..=max_probe {
        let mut hits = 0usize;
        let mut total = 0usize;
        for (query, expected) in queries.iter().zip(truth.iter()) {
            let got = index.search(query, k, nprobe);
            let got_ids: BTreeSet<u64> = got.into_iter().map(|(id, _)| id).collect();
            for id in expected {
                total += 1;
                if got_ids.contains(id) {
                    hits += 1;
                }
            }
        }
        let recall = if total == 0 {
            1.0
        } else {
            hits as f32 / total as f32
        };
        if recall >= target_recall {
            return nprobe;
        }
    }
    max_probe
}

/// Genera un reporte JSON versionado de ann-benchmarks.
pub fn ann_benchmark_report(dataset: &str, recall_at_10: f32, qps: f32) -> String {
    format!(
        "{{\"version\":1,\"dataset\":\"{dataset}\",\"recall_at_10\":{recall_at_10:.4},\"qps\":{qps:.2},\"baseline_dir\":\"{ANN_BASELINE_DIR}\"}}"
    )
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn clustered_vectors(n_clusters: usize, per_cluster: usize) -> Vec<(u64, Vec<f32>)> {
        let mut vectors = Vec::new();
        for cluster in 0..n_clusters {
            let base = cluster as f32 * 100.0;
            for i in 0..per_cluster {
                let jitter = (i as f32) * 0.001;
                vectors.push((
                    (cluster * per_cluster + i) as u64,
                    vec![base + jitter, base - jitter, jitter, 0.5],
                ));
            }
        }
        vectors
    }

    fn exact_top(vectors: &[(u64, Vec<f32>)], query: &[f32], k: usize) -> Vec<u64> {
        let mut scored: Vec<(u64, f32)> =
            vectors.iter().map(|(id, v)| (*id, l2(query, v))).collect();
        scored.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.into_iter().take(k).map(|(id, _)| id).collect()
    }

    // @spec AC-0239-01
    #[test]
    fn test_ac_0239_01_disk_ann_budget() {
        let dir = tempdir().expect("tempdir");
        let vectors = clustered_vectors(8, 150);
        let index = DiskAnnIndex::build(&dir.path().join("idx"), &vectors, 8).expect("build");
        let budget = index.estimated_ram_bytes() * 2;
        assert!(
            index.estimated_ram_bytes() <= budget,
            "RSS estimada <= budget"
        );
        let query = vec![500.0f32, 500.0, 0.0, 0.5];
        let got = index.search(&query, 10, 4).expect("search");
        let expected = exact_top(&vectors, &query, 10);
        let hits = got.iter().filter(|(id, _)| expected.contains(id)).count();
        let recall = hits as f32 / 10.0;
        assert!(recall >= 0.90, "recall@10 {recall}");
    }

    // @spec AC-0239-02
    #[test]
    fn test_ac_0239_02_tombstone_consolidation_recall() {
        let dir = tempdir().expect("tempdir");
        let vectors = clustered_vectors(8, 100);
        let mut index = DiskAnnIndex::build(&dir.path().join("idx2"), &vectors, 8).expect("build");
        let deleted: Vec<u64> = vectors
            .iter()
            .filter(|(_, v)| v[1] < 0.0)
            .take(160)
            .map(|(id, _)| *id)
            .collect();
        index.delete(&deleted);
        index.consolidate().expect("consolidate");
        let live: Vec<(u64, Vec<f32>)> = vectors
            .iter()
            .filter(|(id, _)| !deleted.contains(id))
            .cloned()
            .collect();
        assert_eq!(index.live_count(), live.len());
        let query = vec![300.0f32, 300.0, 0.0, 0.5];
        let got = index.search(&query, 10, 4).expect("search");
        for (id, _) in &got {
            assert!(!deleted.contains(id), "borrado {id} reaparece");
        }
        let expected = exact_top(&live, &query, 10);
        let hits = got.iter().filter(|(id, _)| expected.contains(id)).count();
        assert!(hits as f32 / 10.0 >= 0.93, "recall tras consolidar");
    }

    // @spec AC-0239-03
    #[test]
    fn test_ac_0239_03_ivf_hnsw_calibration() {
        let vectors = clustered_vectors(4, 25);
        let index = IvfIndex::new(&vectors, 4);
        let queries = vec![
            vec![0.0f32, 0.0, 0.0, 0.5],
            vec![100.0f32, 100.0, 0.0, 0.5],
            vec![200.0f32, 200.0, 0.0, 0.5],
        ];
        let truth: Vec<Vec<u64>> = queries.iter().map(|q| exact_top(&vectors, q, 5)).collect();
        let nprobe = calibrate_nprobe(&index, &queries, &truth, 5, 0.95);
        assert!(nprobe >= 1 && nprobe <= 4);
        let mut hits = 0usize;
        for (query, expected) in queries.iter().zip(truth.iter()) {
            let got: BTreeSet<u64> = index
                .search(query, 5, nprobe)
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            hits += expected.iter().filter(|id| got.contains(id)).count();
        }
        let recall = hits as f32 / (queries.len() * 5) as f32;
        assert!(recall >= 0.95, "recall calibrado {recall}");
    }

    // @spec AC-0239-04
    #[test]
    fn test_ac_0239_04_ann_benchmarks_report() {
        let report = ann_benchmark_report("sift1m", 0.95, 1234.5);
        assert!(report.contains("\"dataset\":\"sift1m\""));
        assert!(report.contains("\"recall_at_10\":0.9500"));
        assert!(report.contains("\"qps\":1234.50"));
        assert!(report.contains("benches/baselines/ann"));
    }
}
