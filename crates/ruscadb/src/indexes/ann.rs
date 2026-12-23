//! Busqueda ANN sobre `TableIndexes`: RaBitQ cuantizado y ACORN filtrado
//! (SPEC-0171/0172), con fallbacks exactos cuando la feature no esta activa.

use super::*;
#[cfg(feature = "acorn")]
use crate::acorn::{AcornSearch, Graph};
#[cfg(feature = "rabitq")]
use crate::rabitq::RabitqQuantizer;

impl TableIndexes {
    /// Busqueda ANN en dos etapas con cuantizacion RaBitQ (SPEC-0171).
    ///
    /// Etapa 1: codifica cada vector vivo en `d` bits y estima la distancia L2
    /// con el estimador de RaBitQ (barato, `d/8` bytes por vector). Etapa 2:
    /// re-rankea los `k * rerank_factor` candidatos mas prometedores con la
    /// distancia exacta, de modo que el resultado final es exacto sobre el
    /// subconjunto explorado.
    ///
    /// Solo se aplica a la metrica L2 (el estimador de RaBitQ aproxima L2); con
    /// otra metrica se devuelve el resultado exacto sin cuantizar.
    ///
    /// Args:
    ///     query: Vector de consulta.
    ///     k: Resultados deseados.
    ///     rerank_factor: Multiplicador de candidatos para la segunda etapa.
    ///
    /// Returns:
    ///     Hasta `k` pares `(RecordId, distancia)` ordenados por distancia.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si la dimension no coincide.
    pub(crate) fn quantized_vector_search(
        &self,
        query: &[f32],
        k: usize,
        rerank_factor: usize,
    ) -> Result<Vec<(RecordId, f32)>, RuscaError> {
        let Some(metric) = self.vector.metric else {
            return Ok(Vec::new());
        };
        if k == 0 || self.vector.ids.is_empty() {
            return Ok(Vec::new());
        }
        // Sin el feature `rabitq` el contrato se conserva con el camino exacto
        // (mismas filas y distancias reales, sin cuantizar).
        #[cfg(not(feature = "rabitq"))]
        {
            let _ = rerank_factor;
            self.quantized_exact(query, k, metric)
        }
        #[cfg(feature = "rabitq")]
        {
            if metric != Metric::L2 {
                // Otra metrica: el estimador de RaBitQ no aplica; camino exacto.
                let _ = rerank_factor;
                return self.quantized_exact(query, k, metric);
            }
            let quantizer = RabitqQuantizer::new();
            let mut candidates: Vec<(f32, usize)> = Vec::new();
            for (node, (id, vector)) in self.vector.ids.iter().zip(&self.vector.vectors).enumerate()
            {
                if self.deleted.contains(id) {
                    continue;
                }
                let code = quantizer.encode(vector);
                candidates.push((quantizer.estimate_l2(query, &code), node));
            }
            if candidates.is_empty() {
                return Ok(Vec::new());
            }
            candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            let rerank = k.saturating_mul(rerank_factor.max(1)).max(k);
            let mut results: Vec<(RecordId, f32)> = Vec::new();
            for (_, node) in candidates.into_iter().take(rerank) {
                let (Some(&id), Some(vector)) =
                    (self.vector.ids.get(node), self.vector.vectors.get(node))
                else {
                    continue;
                };
                let distance = ruscadb_vector::distance(metric, query, vector)?;
                results.push((id, distance));
            }
            results.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            results.truncate(k);
            Ok(results)
        }
    }

    /// Busqueda filtrada ACORN sobre el grafo HNSW (SPEC-0172).
    ///
    /// Construye la lista de adyacencia del nivel base del HNSW y recorre el
    /// subgrafo de predicado: los nodos que no cumplen el filtro se atraviesan
    /// (con presupuesto) para no desconectar la busqueda cuando el filtro es
    /// selectivo.
    ///
    /// Args:
    ///     query: Vector de consulta.
    ///     k: Resultados deseados.
    ///     allowed: `RecordId` que cumplen el predicado.
    ///
    /// Returns:
    ///     Hasta `k` pares `(RecordId, distancia)` admitidos, por distancia.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si la consulta no encaja.
    pub(crate) fn acorn_search(
        &self,
        query: &[f32],
        k: usize,
        allowed: &BTreeSet<RecordId>,
    ) -> Result<Vec<(RecordId, f32)>, RuscaError> {
        // Sin `acorn` se mantiene el mismo contrato via FVS (estrategia
        // pre/in/post por selectividad, con recalculo exacto si hace falta).
        #[cfg(not(feature = "acorn"))]
        {
            self.filtered_vector_search(query, k, allowed)
        }
        #[cfg(feature = "acorn")]
        {
            let Some(metric) = self.vector.metric else {
                return Ok(Vec::new());
            };
            let Some(index) = self.vector.index.as_ref() else {
                return Ok(Vec::new());
            };
            if k == 0 || self.vector.ids.is_empty() {
                return Ok(Vec::new());
            }
            let mut graph = Graph::new(self.vector.ids.len());
            for node in 0..self.vector.ids.len() {
                for &neighbor in index.neighbors(node, 0) {
                    if neighbor < graph.len() {
                        graph.connect(node, neighbor);
                    }
                }
            }
            let mask: Vec<bool> = self
                .vector
                .ids
                .iter()
                .map(|id| allowed.contains(id) && !self.deleted.contains(id))
                .collect();
            let entry = index.entry_point().unwrap_or(0);
            let searcher = AcornSearch::new(4);
            let nodes = searcher.filtered_search(&graph, entry, &mask, k, |node| {
                self.vector
                    .vectors
                    .get(node)
                    .and_then(|vector| ruscadb_vector::distance(metric, query, vector).ok())
                    .unwrap_or(f32::MAX)
            });
            Ok(nodes
                .into_iter()
                .filter_map(|node| {
                    let id = *self.vector.ids.get(node)?;
                    let distance =
                        self.vector.vectors.get(node).and_then(|vector| {
                            ruscadb_vector::distance(metric, query, vector).ok()
                        })?;
                    Some((id, distance))
                })
                .collect())
        }
    }
}
