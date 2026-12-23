//! Tests de aceptación del bulk build HNSW con NN-Descent (SPEC-0216).

#![allow(clippy::expect_used)]

use ruscadb_core::{Metric, RuscaError};
use ruscadb_vector::{HnswIndex, HnswParams, distance};

struct Lcg(u64);

impl Lcg {
    fn next_unit(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as f32) / ((1u64 << 31) as f32)
    }
}

fn vectors(count: usize, dim: usize, seed: u64) -> Vec<Vec<f32>> {
    let mut rng = Lcg(seed);
    (0..count)
        .map(|_| (0..dim).map(|_| rng.next_unit() * 2.0 - 1.0).collect())
        .collect()
}

fn params() -> HnswParams {
    HnswParams {
        m: 8,
        ef_construction: 64,
        metric: Metric::L2,
        memory_budget_bytes: None,
    }
}

fn sequential(data: &[Vec<f32>]) -> HnswIndex {
    let mut index = HnswIndex::new(params(), data[0].len()).expect("index");
    index.insert_batch(data).expect("batch");
    index
}

fn parallel(data: &[Vec<f32>], threads: usize) -> HnswIndex {
    let mut index = HnswIndex::new(params(), data[0].len()).expect("index");
    index
        .insert_batch_parallel(data, threads)
        .expect("parallel batch");
    index
}

fn recall(index: &HnswIndex, data: &[Vec<f32>], queries: &[Vec<f32>], k: usize) -> f64 {
    let mut hits = 0usize;
    let mut total = 0usize;
    for query in queries {
        let mut exact: Vec<(usize, f32)> = data
            .iter()
            .enumerate()
            .map(|(id, vector)| (id, distance(Metric::L2, query, vector).expect("distance")))
            .collect();
        exact.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let expected: Vec<usize> = exact.into_iter().take(k).map(|(id, _)| id).collect();
        let got = index.search(query, k, 64).expect("search");
        hits += got.iter().filter(|(id, _)| expected.contains(id)).count();
        total += expected.len();
    }
    hits as f64 / total as f64
}

#[test] // @spec AC-0216-01
fn test_ac_0216_01_parallel_recall() {
    let data = vectors(400, 24, 42);
    let queries = vectors(40, 24, 7);
    let sequential_index = sequential(&data);
    let parallel_index = parallel(&data, 4);
    let sequential_recall = recall(&sequential_index, &data, &queries, 10);
    let parallel_recall = recall(&parallel_index, &data, &queries, 10);
    println!("recall secuencial={sequential_recall:.3} paralelo={parallel_recall:.3}");
    assert!(
        parallel_recall >= 0.90,
        "recall paralelo absoluto {parallel_recall:.3} < 0.90"
    );
    assert!(
        parallel_recall >= sequential_recall * 0.95,
        "recall paralelo {parallel_recall:.3} < 95% del secuencial {sequential_recall:.3}"
    );

    let data_small = vectors(1000, 24, 99);
    let start = std::time::Instant::now();
    let _ = sequential(&data_small);
    let sequential_time = start.elapsed();
    let start = std::time::Instant::now();
    let _ = parallel(&data_small, 4);
    let parallel_time = start.elapsed();
    println!("tiempo secuencial={sequential_time:?} paralelo={parallel_time:?}");
}

#[test] // @spec AC-0216-02
fn test_ac_0216_02_parallel_deterministic() {
    let data = vectors(200, 16, 123);
    let first = parallel(&data, 4);
    let second = parallel(&data, 4);
    assert_eq!(first.len(), second.len());
    assert_eq!(first.entry_point(), second.entry_point());
    assert_eq!(first.levels(), second.levels());
    for node in 0..first.len() {
        for layer in 0..first.levels().max(second.levels()) {
            assert_eq!(
                first.neighbors(node, layer),
                second.neighbors(node, layer),
                "nodo {node} capa {layer}"
            );
        }
    }
}

#[test] // @spec AC-0216-03
fn test_ac_0216_03_parallel_memory() {
    let data = vectors(200, 16, 5);
    let mut index = HnswIndex::new(
        HnswParams {
            m: 8,
            ef_construction: 32,
            metric: Metric::L2,
            memory_budget_bytes: Some(1),
        },
        data[0].len(),
    )
    .expect("index");
    let error = index
        .insert_batch_parallel(&data, 4)
        .expect_err("presupuesto");
    assert!(matches!(error, RuscaError::ResourceLimit { .. }));
    assert_eq!(index.len(), 0, "no debe publicar un lote parcial");

    // Repetición acotada: el índice no crece entre intentos fallidos.
    for _ in 0..3 {
        assert!(index.insert_batch_parallel(&data, 4).is_err());
        assert_eq!(index.len(), 0);
    }
}

#[test] // @spec AC-0216-04
fn test_ac_0216_04_parallel_fallback() {
    let data = vectors(20, 12, 77);
    let direct = sequential(&data);
    let fallback = parallel(&data, 4);
    assert_eq!(direct.len(), fallback.len());
    assert_eq!(direct.entry_point(), fallback.entry_point());
    for node in 0..direct.len() {
        for layer in 0..direct.levels() {
            assert_eq!(
                direct.neighbors(node, layer),
                fallback.neighbors(node, layer)
            );
        }
    }
}
