//! NN-Descent: construcción aproximada de un grafo k-NN (SPEC-0215).
//!
//! Implementa el algoritmo de Dong, Moses & Li (WWW 2011): se parte de un
//! grafo aleatorio determinista y se refina iterativamente uniendo los
//! vecinos de cada nodo con los vecinos de sus vecinos. Cada iteración es
//! paralelizable por nodo porque lee el grafo anterior inmutable y escribe su
//! propia salida; la reducción es determinista (mismo `seed`, `k`, `threads`).
//!
//! Complejidad por iteración: `O(n · k² · d)`; con `T` hilos,
//! `O(n · k² · d / T)` más el overhead de sincronización por iteración.

use ruscadb_core::{Metric, RuscaError};

use crate::distance::raw_distance;
use crate::rng::Rng;

/// Construye un grafo k-NN aproximado con NN-Descent.
///
/// Args:
///     vectors: Vectores de entrada (todos de la misma dimensión).
///     k: Vecinos por nodo (`1..n`); se recorta a `n - 1`.
///     metric: Métrica de distancia.
///     threads: Hilos de trabajo (`>= 1`); `1` ejecuta el camino secuencial.
///     max_iter: Iteraciones máximas de refinamiento (`>= 1`).
///     seed: Semilla determinista del grafo inicial.
///
/// Returns:
///     `graph[i]` = ids de los `k` vecinos más cercanos de `i`, ordenados por
///     distancia ascendente y desempatados por id.
///
/// Errors:
///     [`RuscaError::DimensionMismatch`] si los vectores no comparten dimensión
///     o si `k == 0` con `n > 1`.
pub(crate) fn build_knn_graph(
    vectors: &[Vec<f32>],
    k: usize,
    metric: Metric,
    threads: usize,
    max_iter: usize,
    seed: u64,
) -> Result<Vec<Vec<usize>>, RuscaError> {
    let n = vectors.len();
    if n <= 1 {
        return Ok(vec![Vec::new(); n]);
    }
    let dim = vectors[0].len();
    for vector in vectors {
        if vector.len() != dim {
            return Err(RuscaError::DimensionMismatch {
                expected: dim,
                actual: vector.len(),
            });
        }
    }
    if k == 0 {
        return Err(RuscaError::InvalidConfig(
            "k debe ser >= 1 para construir el grafo k-NN".to_string(),
        ));
    }
    let k = k.min(n - 1);
    let mut graph = initial_graph(n, k, seed);
    let iterations = max_iter.max(1);
    let threads = threads.max(1).min(n);
    for _ in 0..iterations {
        let next = refine_all(vectors, &graph, k, metric, threads);
        if next == graph {
            break;
        }
        graph = next;
    }
    Ok(graph)
}

/// Grafo inicial aleatorio determinista (sin auto-bucles).
fn initial_graph(n: usize, k: usize, seed: u64) -> Vec<Vec<usize>> {
    let mut graph = Vec::with_capacity(n);
    for node in 0..n {
        let mut rng = Rng::new(seed ^ (node as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut chosen: Vec<usize> = Vec::with_capacity(k);
        while chosen.len() < k {
            let candidate = (rng.next_u64() % n as u64) as usize;
            if candidate != node && !chosen.contains(&candidate) {
                chosen.push(candidate);
            }
        }
        graph.push(chosen);
    }
    graph
}

/// Refina todos los nodos usando el grafo anterior como lectura inmutable.
fn refine_all(
    vectors: &[Vec<f32>],
    graph: &[Vec<usize>],
    k: usize,
    metric: Metric,
    threads: usize,
) -> Vec<Vec<usize>> {
    let n = vectors.len();
    if threads <= 1 {
        return (0..n)
            .map(|node| refine_node(node, graph, vectors, k, metric))
            .collect();
    }
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n];
    let chunk = n.div_ceil(threads);
    std::thread::scope(|scope| {
        for (chunk_index, output) in next.chunks_mut(chunk).enumerate() {
            let start = chunk_index * chunk;
            scope.spawn(move || {
                for (offset, slot) in output.iter_mut().enumerate() {
                    *slot = refine_node(start + offset, graph, vectors, k, metric);
                }
            });
        }
    });
    next
}

/// Une vecinos y vecinos-de-vecinos de un nodo, puntúa y conserva los `k`.
fn refine_node(
    node: usize,
    graph: &[Vec<usize>],
    vectors: &[Vec<f32>],
    k: usize,
    metric: Metric,
) -> Vec<usize> {
    let mut candidates: Vec<usize> = Vec::with_capacity(k + k * k);
    for &neighbor in &graph[node] {
        push_unique(&mut candidates, neighbor);
        for &candidate in &graph[neighbor] {
            push_unique(&mut candidates, candidate);
        }
    }
    candidates.retain(|&candidate| candidate != node);
    prune(node, candidates, vectors, k, metric)
}

/// Añade `candidate` si no está ya presente.
fn push_unique(list: &mut Vec<usize>, candidate: usize) {
    if !list.contains(&candidate) {
        list.push(candidate);
    }
}

/// Puntúa candidatos, elimina duplicados y conserva los `k` mejores.
fn prune(
    node: usize,
    mut candidates: Vec<usize>,
    vectors: &[Vec<f32>],
    k: usize,
    metric: Metric,
) -> Vec<usize> {
    candidates.sort_unstable();
    candidates.dedup();
    candidates.retain(|&candidate| candidate != node);
    let mut scored: Vec<(usize, f32)> = candidates
        .into_iter()
        .map(|candidate| {
            (
                candidate,
                raw_distance(metric, &vectors[node], &vectors[candidate]),
            )
        })
        .collect();
    scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    scored.truncate(k);
    scored.into_iter().map(|(candidate, _)| candidate).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn random_vectors(count: usize, dim: usize, seed: u64) -> Vec<Vec<f32>> {
        let mut rng = Rng::new(seed);
        (0..count)
            .map(|_| {
                (0..dim)
                    .map(|_| (rng.next_unit() as f32) * 2.0 - 1.0)
                    .collect()
            })
            .collect()
    }

    #[test]
    fn graph_is_deterministic_across_thread_counts() {
        let vectors = random_vectors(60, 8, 7);
        let one = build_knn_graph(&vectors, 8, Metric::L2, 1, 6, 11).expect("1 thread");
        let four = build_knn_graph(&vectors, 8, Metric::L2, 4, 6, 11).expect("4 threads");
        assert_eq!(one, four);
    }

    #[test]
    fn graph_respects_k_and_excludes_self() {
        let vectors = random_vectors(40, 5, 3);
        let graph = build_knn_graph(&vectors, 6, Metric::L2, 2, 4, 5).expect("graph");
        for (node, neighbors) in graph.iter().enumerate() {
            assert_eq!(neighbors.len(), 6);
            assert!(!neighbors.contains(&node));
        }
    }

    #[test]
    fn rejects_inconsistent_dimensions() {
        let vectors = vec![vec![0.0, 1.0], vec![0.0]];
        let error = build_knn_graph(&vectors, 1, Metric::L2, 2, 2, 1).expect_err("dims");
        assert!(matches!(error, RuscaError::DimensionMismatch { .. }));
    }
}
