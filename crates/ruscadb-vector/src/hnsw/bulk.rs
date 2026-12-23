//! Construcción bulk de HNSW con NN-Descent paralelo (SPEC-0216).
//!
//! Se separa de `hnsw.rs` para respetar el ratchet de tamaño. El módulo es
//! hijo de `hnsw`, por lo que puede usar sus campos privados sin exponerlos.

use ruscadb_core::{Metric, RuscaError};

use super::{HnswIndex, Node, estimate_footprint};
use crate::distance::raw_distance;

/// Construye un lote grande con NN-Descent paralelo.
///
/// Solo aplica a un índice vacío: construye un grafo k-NN aproximado
/// determinista, lo convierte en capas HNSW y fija el punto de entrada. Con
/// `threads == 1`, lote pequeño o índice no vacío delega en el camino
/// secuencial.
///
/// Args:
///     index: Índice destino (debe estar vacío para el camino paralelo).
///     vectors: Vectores de dimensión `index.dim`.
///     threads: Hilos de construcción (`>= 1`).
///
/// Returns:
///     Ids de nodo asignados, en el orden de entrada.
///
/// Errors:
///     [`RuscaError::DimensionMismatch`] si algún vector no coincide;
///     [`RuscaError::ResourceLimit`] si el budget de RAM no admite el lote.
pub(super) fn insert_batch_parallel(
    index: &mut HnswIndex,
    vectors: &[Vec<f32>],
    threads: usize,
) -> Result<Vec<usize>, RuscaError> {
    if vectors.is_empty() {
        return Ok(Vec::new());
    }
    for vector in vectors {
        if vector.len() != index.dim {
            return Err(RuscaError::DimensionMismatch {
                expected: index.dim,
                actual: vector.len(),
            });
        }
    }
    if let Some(budget) = index.params.memory_budget_bytes {
        let projected =
            estimate_footprint(index.nodes.len() + vectors.len(), index.params.m, index.dim);
        if projected > budget {
            return Err(RuscaError::ResourceLimit {
                resource: "hnsw_ram".to_string(),
                limit: budget,
                actual: projected,
            });
        }
    }
    // El merge incremental de shards cambia el grafo; para no degradar la
    // calidad se construye solo en bulk (índice vacío) y se delega el resto.
    if threads <= 1 || vectors.len() < 64 || !index.nodes.is_empty() {
        return index.insert_batch(vectors);
    }

    let k = index.params.m.min(vectors.len() - 1).max(1);
    let graph = crate::nndescent::build_knn_graph(
        vectors,
        k,
        index.params.metric,
        threads,
        4,
        0x5EED_5EED_5EED_5EED,
    )?;
    index.nodes.reserve(vectors.len());
    let mut levels = Vec::with_capacity(vectors.len());
    for _ in vectors {
        levels.push(index.rng.random_level(index.params.m));
    }
    for (id, vector) in vectors.iter().enumerate() {
        index.nodes.push(Node {
            vector: vector.clone(),
            neighbors: vec![Vec::new(); levels[id] + 1],
        });
    }

    // Capa 0: simetriza el grafo k-NN y poda a `2m`.
    let max_layer_zero = index.max_connections(0);
    let mut layer_zero = graph.clone();
    for node in 0..layer_zero.len() {
        for neighbor in layer_zero[node].clone() {
            if !layer_zero[neighbor].contains(&node) {
                layer_zero[neighbor].push(node);
            }
        }
    }
    for (node, candidates) in layer_zero.into_iter().enumerate() {
        let pruned = prune_candidates(
            node,
            candidates,
            max_layer_zero,
            index.params.metric,
            &index.nodes,
        );
        index.nodes[node].neighbors[0] = pruned;
    }

    // Capas superiores: subconjunto de nodos con nivel >= layer.
    let top_level = levels.iter().copied().max().unwrap_or(0);
    for layer in 1..=top_level {
        let layer_nodes: Vec<usize> = (0..levels.len())
            .filter(|&node| levels[node] >= layer)
            .collect();
        for &node in &layer_nodes {
            let mut candidates: Vec<usize> = graph[node]
                .iter()
                .copied()
                .filter(|&candidate| levels[candidate] >= layer)
                .collect();
            if candidates.len() < index.params.m {
                candidates.extend(layer_nodes.iter().copied());
            }
            let pruned = prune_candidates(
                node,
                candidates,
                index.params.m,
                index.params.metric,
                &index.nodes,
            );
            index.nodes[node].neighbors[layer] = pruned;
        }
    }

    // Punto de entrada determinista: mayor nivel y, a igualdad, mayor id
    // (equivalente al último nodo que eleva `top_level` en el secuencial).
    let entry = (0..levels.len())
        .filter(|&node| levels[node] == top_level)
        .max()
        .unwrap_or(0);
    index.entry = Some(entry);
    index.top_level = top_level;
    Ok((0..vectors.len()).collect())
}

/// Poda una lista de vecinos por distancia y desempata por id.
fn prune_candidates(
    node: usize,
    mut candidates: Vec<usize>,
    max: usize,
    metric: Metric,
    nodes: &[Node],
) -> Vec<usize> {
    candidates.sort_unstable();
    candidates.dedup();
    candidates.retain(|&candidate| candidate != node && candidate < nodes.len());
    let mut scored: Vec<(usize, f32)> = candidates
        .into_iter()
        .map(|candidate| {
            (
                candidate,
                raw_distance(metric, &nodes[node].vector, &nodes[candidate].vector),
            )
        })
        .collect();
    scored.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    scored.truncate(max);
    scored.into_iter().map(|(candidate, _)| candidate).collect()
}
