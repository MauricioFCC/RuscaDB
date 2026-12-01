//! Índices por tabla mantenidos en memoria por la fachada (SPEC-0017).
//!
//! Para cada tabla se conservan tres estructuras derivadas de los `Record`:
//!
//! - un [`HnswIndex`] con los embeddings (`record.vector`), mapeado a
//!   [`RecordId`] por orden de inserción;
//! - un [`CsrGraph`] con las aristas salientes (`record.edges.out`), con una
//!   numeración densa de nodos (`NodeId`) ↔ [`RecordId`];
//! - un [`InvertedIndex`] por cada columna `TEXT` del esquema, indexando el
//!   escalar de texto de esa columna.
//!
//! Los índices son **derivados del heap**: no se serializan; al abrir la base
//! se reconstruyen escaneando las tablas ([`Database::rebuild_indexes`]), lo que
//! garantiza durabilidad sin un formato de índice persistente (fuera de
//! alcance de SPEC-0017).

use std::collections::{BTreeMap, BTreeSet};

use ruscadb_btree::BPlusTree;
use ruscadb_core::{Metric, Record, RecordId, RuscaError, ScalarValue};
use ruscadb_fts::InvertedIndex;
use ruscadb_fvs::{
    FvsStrategy, VectorSet, choose_strategy, search_auto_indexed, search_filtered, selectivity,
};
use ruscadb_graph::{CsrGraph, Direction, NodeId};
use ruscadb_vector::{HnswIndex, HnswParams};

use crate::acorn::{AcornSearch, Graph};
use crate::catalog::{Catalog, ColumnType, TableDef};
use crate::database::Database;
use crate::heap::{RowLocator, heap_read, heap_scan};
use crate::rabitq::RabitqQuantizer;

/// Orden (máximo de hijos por nodo) del B+tree del índice primario.
const PRIMARY_INDEX_ORDER: usize = 8;

/// Índices derivados de una tabla (vector, grafo y full-text por columna).
#[derive(Default)]
pub(crate) struct TableIndexes {
    vector: VectorIndex,
    graph: GraphIndex,
    fts: BTreeMap<String, InvertedIndex>,
    /// `RecordId` borrados lógicamente (tombstone): quedan fuera de los índices.
    deleted: BTreeSet<RecordId>,
    /// Veces que se compiló el CSR de esta tabla (SPEC-0212: 1 por lote).
    builds: u64,
}

/// Índice vectorial + mapeo de ids de nodo HNSW a `RecordId`.
#[derive(Default)]
struct VectorIndex {
    index: Option<HnswIndex>,
    /// `RecordId` por id de nodo HNSW (orden de inserción).
    ids: Vec<RecordId>,
    /// Copia de los vectores indexados (paralela a `ids`), para FVS (SPEC-0024).
    vectors: Vec<Vec<f32>>,
    /// Métrica del espacio vectorial (fijada por el primer embedding).
    metric: Option<Metric>,
}

/// Grafo CSR + mapeo bidireccional `RecordId` ↔ `NodeId`.
#[derive(Default)]
struct GraphIndex {
    graph: CsrGraph,
    to_node: BTreeMap<RecordId, NodeId>,
    from_node: Vec<RecordId>,
}

impl TableIndexes {
    /// Indica si la tabla tiene al menos un vector indexado.
    ///
    /// Returns:
    ///     `true` si hay embeddings en el índice HNSW.
    pub(crate) fn has_vector(&self) -> bool {
        self.vector
            .index
            .as_ref()
            .is_some_and(|index| !index.is_empty())
    }

    /// Número de vectores indexados en la tabla (SPEC-0062).
    ///
    /// Returns:
    ///     La longitud del corpus vectorial del índice (0 si no hay ninguno).
    pub(crate) fn vector_len(&self) -> usize {
        self.vector.vectors.len()
    }

    /// Métrica del espacio vectorial fijada por el primer embedding (SPEC-0062).
    ///
    /// Returns:
    ///     La métrica del índice, o `None` si aún no se indexó ningún vector.
    pub(crate) fn vector_metric(&self) -> Option<Metric> {
        self.vector.metric
    }

    /// Nombres de las columnas con índice FTS (SPEC-0063).
    ///
    /// Returns:
    ///     Las claves del mapa de índices invertidos (cola FTS de la tabla).
    pub(crate) fn text_columns(&self) -> Vec<String> {
        self.fts.keys().cloned().collect()
    }

    /// Indica si la tabla tiene al menos un nodo en el grafo (alguna arista).
    ///
    /// Returns:
    ///     `true` si el CSR tiene nodos.
    pub(crate) fn has_graph(&self) -> bool {
        self.graph.graph.node_count() > 0
    }

    /// Busca el top-k exacto restringido a `allowed` usando FVS (SPEC-0024).
    ///
    /// Construye el corpus vectorial de la tabla (sin las entradas borradas) y
    /// delega en FVS, que elige la estrategia por selectividad
    /// (`PreFilter`/`InFilter`/`PostFilter`). `PostFilter` es sonido pero puede
    /// devolver menos de `k` ítems; en ese caso se recalcula de forma exacta
    /// (`PreFilter`) para garantizar NF-0024-01.
    ///
    /// Args:
    ///     query: Vector de consulta (misma dimensión que el índice).
    ///     k: Número máximo de resultados.
    ///     allowed: `RecordId` que sobreviven al filtro `WHERE`.
    ///
    /// Returns:
    ///     Hasta `k` pares `(RecordId, distancia)` ordenados por distancia
    ///     ascendente; solo ids en `allowed`.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si `query` no coincide con la
    ///     dimensión del corpus.
    pub(crate) fn filtered_vector_search(
        &self,
        query: &[f32],
        k: usize,
        allowed: &BTreeSet<RecordId>,
    ) -> Result<Vec<(RecordId, f32)>, RuscaError> {
        let Some(metric) = self.vector.metric else {
            return Ok(Vec::new());
        };
        let (set, node_of) = self.vector_corpus(metric)?;
        let allowed_nodes: BTreeSet<u64> = allowed
            .iter()
            .filter_map(|id| node_of.get(id).copied())
            .collect();
        let hits = fvs_top_k(&set, query, k, &allowed_nodes)?;
        Ok(hits
            .into_iter()
            .filter_map(|(node, distance)| {
                self.vector
                    .ids
                    .get(node as usize)
                    .copied()
                    .map(|id| (id, distance))
            })
            .collect())
    }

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
        if metric != Metric::L2 {
            // Otra metrica: el estimador de RaBitQ no aplica; camino exacto.
            return self.quantized_exact(query, k, metric);
        }
        let quantizer = RabitqQuantizer::new();
        let mut candidates: Vec<(f32, usize)> = Vec::new();
        for (node, (id, vector)) in self.vector.ids.iter().zip(&self.vector.vectors).enumerate() {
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
                let distance = self
                    .vector
                    .vectors
                    .get(node)
                    .and_then(|vector| ruscadb_vector::distance(metric, query, vector).ok())?;
                Some((id, distance))
            })
            .collect())
    }

    /// Exporta vectores + adyacencia del nivel base a `PersistentHnsw`.
    ///
    /// Returns:
    ///     Snapshot serializable (SPEC-0173).
    pub(crate) fn vector_snapshot(&self) -> crate::persistent_hnsw::PersistentHnsw {
        let dimension = self.vector.vectors.first().map_or(0, Vec::len);
        let mut snapshot = crate::persistent_hnsw::PersistentHnsw::with_dimension(dimension);
        for (node, vector) in self.vector.vectors.iter().enumerate() {
            let neighbors: Vec<u32> = self
                .vector
                .index
                .as_ref()
                .map(|index| {
                    index
                        .neighbors(node, 0)
                        .iter()
                        .map(|neighbor| *neighbor as u32)
                        .collect()
                })
                .unwrap_or_default();
            snapshot.insert(node as u64, vector.clone(), neighbors);
        }
        snapshot
    }

    /// Camino exacto usado cuando la metrica no es L2.
    fn quantized_exact(
        &self,
        query: &[f32],
        k: usize,
        metric: Metric,
    ) -> Result<Vec<(RecordId, f32)>, RuscaError> {
        let mut results: Vec<(RecordId, f32)> = Vec::new();
        for (id, vector) in self.vector.ids.iter().zip(&self.vector.vectors) {
            if self.deleted.contains(id) {
                continue;
            }
            results.push((*id, ruscadb_vector::distance(metric, query, vector)?));
        }
        results.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        results.truncate(k);
        Ok(results)
    }

    /// Busca el top-k restringido a `allowed` con iFVS sobre el índice HNSW.
    ///
    /// Cablea `ruscadb_fvs::search_auto_indexed` (SPEC-0047) sobre el
    /// `HnswIndex` real de la tabla (SPEC-0048). La estrategia se elige por
    /// selectividad `s = |allowed| / total`:
    ///
    /// - `PreFilter` (`s < 0.05`): fuerza bruta restringida; exacta.
    /// - `InFilter` (`0.05 <= s < 0.6`): iFVS (in-filter vector search,
    ///   arXiv:2607.22922) sobre el grafo; exacta cuando la amplitud de
    ///   búsqueda cubre el corpus (corpus pequeños/tests).
    /// - `PostFilter` (`s >= 0.6`): top-sobre-muestreado y filtro; sonora.
    ///
    /// En cualquier estrategia, si el resultado no alcanza `min(k, |allowed|)`
    /// (el vecindario cercano quedó fuera del filtro) se recalcula de forma
    /// exacta; si sí lo alcanza, el resultado es ya el top-k permitido exacto.
    ///
    /// Args:
    ///     query: Vector de consulta (misma dimensión que el índice).
    ///     k: Número máximo de resultados.
    ///     allowed: `RecordId` que sobreviven al filtro `WHERE`.
    ///
    /// Returns:
    ///     Hasta `k` pares `(RecordId, distancia)` ordenados por distancia
    ///     ascendente; solo ids en `allowed`.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si `query` no coincide con la
    ///     dimensión del índice.
    pub(crate) fn ifvs_vector_search(
        &self,
        query: &[f32],
        k: usize,
        allowed: &BTreeSet<RecordId>,
    ) -> Result<Vec<(RecordId, f32)>, RuscaError> {
        let Some(index) = self.vector.index.as_ref() else {
            return Ok(Vec::new());
        };
        if k == 0 || allowed.is_empty() {
            return Ok(Vec::new());
        }
        let node_of = self.node_map();
        let allowed_nodes: BTreeSet<u64> = allowed
            .iter()
            .filter_map(|id| node_of.get(id).copied())
            .collect();
        let total = index.len();
        let mut hits = search_auto_indexed(index, query, k, &allowed_nodes, total)?;
        // Si `search_auto_indexed` no alcanza `min(k, |allowed|)`, su resultado
        // no cubre el top-k permitido (el vecindario cercano quedó filtrado):
        // se recalcula de forma exacta. Alcanzarlo implica exactitud, porque el
        // top-`4k` global contiene los `k` permitidos más cercanos.
        let target = k.min(allowed_nodes.len());
        if hits.len() < target {
            hits = exact_indexed_top_k(index, query, k, &allowed_nodes)?;
        } else {
            hits.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        }
        Ok(hits
            .into_iter()
            .filter_map(|(node, distance)| {
                self.vector
                    .ids
                    .get(node as usize)
                    .copied()
                    .map(|id| (id, distance))
            })
            .collect())
    }

    /// Mapa `RecordId -> id de nodo HNSW` (orden de inserción).
    ///
    /// Returns:
    ///     Un mapa de cada `RecordId` indexado a su id de nodo HNSW.
    fn node_map(&self) -> BTreeMap<RecordId, u64> {
        self.vector
            .ids
            .iter()
            .enumerate()
            .map(|(node, id)| (*id, node as u64))
            .collect()
    }

    /// Construye el corpus FVS de la tabla, omitiendo las entradas borradas.
    ///
    /// Args:
    ///     metric: Métrica del espacio vectorial.
    ///
    /// Returns:
    ///     El [`VectorSet`] (ids = índice de nodo) y el mapa `RecordId -> nodo`.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si los vectores del índice no son
    ///     homogéneos (no ocurre: HNSW los valida al insertar).
    fn vector_corpus(
        &self,
        metric: Metric,
    ) -> Result<(VectorSet, BTreeMap<RecordId, u64>), RuscaError> {
        let mut set = VectorSet::new(metric);
        let mut node_of = BTreeMap::new();
        for (node, (id, vector)) in self
            .vector
            .ids
            .iter()
            .zip(self.vector.vectors.iter())
            .enumerate()
        {
            if self.deleted.contains(id) {
                continue;
            }
            set.insert(node as u64, vector.clone())?;
            node_of.insert(*id, node as u64);
        }
        Ok((set, node_of))
    }

    /// Busca en el índice invertido de la columna `column`.
    ///
    /// Args:
    ///     column: Columna `TEXT` indexada.
    ///     query: Texto de la consulta (se tokeniza).
    ///     k: Número máximo de documentos.
    ///
    /// Returns:
    ///     `RecordId` ordenados por BM25 descendente; vacío si no hay índice.
    pub(crate) fn text_search(&self, column: &str, query: &str, k: usize) -> Vec<RecordId> {
        self.fts
            .get(column)
            .map(|index| {
                index
                    .search(query, k)
                    .into_iter()
                    .map(|(id, _)| id)
                    .filter(|id| !self.deleted.contains(id))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Calcula las semillas de un `TRAVERSE` a partir de los candidatos.
    ///
    /// Las semillas son los candidatos **raíz** (sin aristas entrantes); si
    /// ninguno es raíz (p. ej. un ciclo) se usan todos los candidatos que
    /// pertenecen al grafo. Los candidatos sin aristas quedan fuera.
    ///
    /// Args:
    ///     candidates: `RecordId` que sobreviven al `WHERE`, en orden.
    ///
    /// Returns:
    ///     Semillas en el orden recibido.
    pub(crate) fn traversal_seeds(&self, candidates: &[RecordId]) -> Vec<RecordId> {
        let roots: Vec<RecordId> = candidates
            .iter()
            .copied()
            .filter(|id| !self.deleted.contains(id) && self.is_root(id))
            .collect();
        if !roots.is_empty() {
            return roots;
        }
        candidates
            .iter()
            .copied()
            .filter(|id| !self.deleted.contains(id) && self.graph.to_node.contains_key(id))
            .collect()
    }

    /// Recorre el grafo desde `seeds` hasta `depth` y devuelve los registros.
    ///
    /// Args:
    ///     seeds: Nodos de origen (raíces del grafo).
    ///     depth: Profundidad máxima del recorrido (`DEPTH`).
    ///
    /// Returns:
    ///     `RecordId` alcanzables en orden BFS, sin duplicados.
    pub(crate) fn traverse(&self, seeds: &[RecordId], depth: u16) -> Vec<RecordId> {
        let mut ordered = Vec::new();
        let mut seen = BTreeSet::new();
        for seed in seeds {
            let Some(&node) = self.graph.to_node.get(seed) else {
                continue;
            };
            for reached in self
                .graph
                .graph
                .traverse(node, Direction::Out, depth, usize::MAX)
            {
                if let Some(record) = self.graph.from_node.get(reached as usize).copied()
                    && !self.deleted.contains(&record)
                    && seen.insert(record)
                {
                    ordered.push(record);
                }
            }
        }
        ordered
    }

    /// Indexa un registro recién insertado en los tres modelos.
    ///
    /// Args:
    ///     record: Registro completo (escalares, vector y aristas).
    ///     table: Definición de la tabla (para localizar columnas `TEXT`).
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si un vector no coincide con la
    ///     dimensión del índice de la tabla.
    pub(crate) fn index_record(
        &mut self,
        record: &Record,
        table: &TableDef,
    ) -> Result<(), RuscaError> {
        self.index_vector(record)?;
        self.index_graph(record);
        self.index_text(record, table);
        Ok(())
    }

    /// Compila el CSR acumulado (idempotente; llamar tras indexar).
    ///
    /// Incrementa el contador de builds de la tabla, usado por SPEC-0212 para
    /// verificar que un lote dispara **un solo** build (no uno por fila).
    pub(crate) fn finalize(&mut self) {
        self.graph.graph.build();
        self.builds = self.builds.saturating_add(1);
    }

    /// Número de builds del CSR realizados para esta tabla.
    ///
    /// Returns:
    ///     Contador monótono de compilaciones del grafo.
    pub(crate) fn build_count(&self) -> u64 {
        self.builds
    }

    /// Retira un registro de los índices derivados (borrado lógico).
    ///
    /// Marca su `RecordId` como tombstone y lo elimina del índice invertido; las
    /// búsquedas vectorial y de grafo lo filtran por el tombstone para no
    /// devolverlo (SPEC-0022, FR-0022-02).
    ///
    /// Args:
    ///     record: Registro borrado (se usa su `id`).
    pub(crate) fn remove_record(&mut self, record: &Record) {
        self.deleted.insert(record.id);
        for index in self.fts.values_mut() {
            index.remove(&record.id);
        }
    }

    /// Indexa una fila viva durante la reconstrucción de índices (SPEC-0101).
    ///
    /// **WHAT**: variante de [`TableIndexes::index_record`] para el *rebuild*
    /// desde el heap: indexa el vector y el texto igual, pero solo añade aristas
    /// del CSR cuyo destino sea una fila viva (`live`). **WHY**: tras el
    /// `reap()` una fila purgada puede seguir siendo destino de una arista viva
    /// (p. ej. `b -> d` con `d` purgado); indexarla crearía un nodo huérfano.
    /// **WHERE**: usado por [`Database::rebuild_indexes`].
    ///
    /// Args:
    ///     record: Registro vivo del heap (sin `deleted_tx`).
    ///     table: Definición de la tabla (columnas `TEXT`).
    ///     live: `RecordId` de todas las filas vivas de la tabla.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si un vector no coincide con la
    ///     dimensión del índice de la tabla.
    fn index_live_record(
        &mut self,
        record: &Record,
        table: &TableDef,
        live: &BTreeSet<RecordId>,
    ) -> Result<(), RuscaError> {
        self.index_vector(record)?;
        self.index_graph_restricted(record, live);
        self.index_text(record, table);
        Ok(())
    }

    /// Número de aristas únicas del CSR de la tabla (introspección, SPEC-0085).
    ///
    /// Returns:
    ///     La cardinalidad de aristas del grafo compilado.
    pub(crate) fn graph_edge_count(&self) -> usize {
        self.graph.graph.edge_count()
    }

    /// Número de documentos vivos del índice invertido de `column`.
    ///
    /// Args:
    ///     column: Columna `TEXT` indexada.
    ///
    /// Returns:
    ///     El número de documentos vivos (0 si no hay índice para la columna).
    pub(crate) fn fts_doc_count(&self, column: &str) -> usize {
        self.fts.get(column).map_or(0, InvertedIndex::doc_count)
    }

    /// Número total de postings del índice invertido de `column`.
    ///
    /// Args:
    ///     column: Columna `TEXT` indexada.
    ///
    /// Returns:
    ///     La suma de postings (0 si no hay índice para la columna).
    pub(crate) fn fts_posting_count(&self, column: &str) -> usize {
        self.fts.get(column).map_or(0, InvertedIndex::posting_count)
    }

    /// Reindexa el texto de un registro actualizado (sin tombstone).
    ///
    /// Retira el `RecordId` de todos los índices invertidos y lo reinserta con el
    /// texto actual del registro. Una actualización escalar no altera el vector
    /// ni las aristas, así que los índices HNSW y CSR no cambian (SPEC-0043).
    ///
    /// Args:
    ///     record: Registro actualizado (mismo `id`).
    ///     table: Definición de la tabla (columnas `TEXT`).
    pub(crate) fn refresh_text(&mut self, record: &Record, table: &TableDef) {
        for index in self.fts.values_mut() {
            index.remove(&record.id);
        }
        self.index_text(record, table);
    }

    /// Inserta el embedding del registro en el índice HNSW.
    fn index_vector(&mut self, record: &Record) -> Result<(), RuscaError> {
        let Some(embedding) = record.vector.as_ref() else {
            return Ok(());
        };
        if self.vector.index.is_none() {
            let params = HnswParams::new(embedding.meta.metric);
            self.vector.index = Some(HnswIndex::new(params, embedding.values.len())?);
            self.vector.metric = Some(embedding.meta.metric);
        }
        if let Some(index) = self.vector.index.as_mut() {
            index.insert(&embedding.values)?;
            self.vector.ids.push(record.id);
            self.vector.vectors.push(embedding.values.clone());
        }
        Ok(())
    }

    /// Indexa un lote de registros: un `insert_batch` HNSW y un pase de grafo/texto.
    ///
    /// A diferencia de llamar [`Self::index_record`] por fila, reserva la
    /// capacidad del HNSW una sola vez y agrupa la construcción (SPEC-0212).
    /// Los vectores se validan antes de insertar para no dejar el índice a
    /// medias si una dimensión no cuadra.
    ///
    /// Args:
    ///     records: Registros ya validados del lote.
    ///     table: Definición de la tabla (columnas `TEXT`).
    ///
    /// Returns:
    ///     `Ok(())` tras indexar el lote.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si un vector rompe la dimensión.
    pub(crate) fn index_records_bulk(
        &mut self,
        records: &[Record],
        table: &TableDef,
    ) -> Result<(), RuscaError> {
        let embeddings: Vec<(&Record, &ruscadb_core::Embedding)> = records
            .iter()
            .filter_map(|record| record.vector.as_ref().map(|embedding| (record, embedding)))
            .collect();
        if !embeddings.is_empty() {
            let dim = self
                .vector
                .index
                .as_ref()
                .map_or(embeddings[0].1.values.len(), HnswIndex::dim);
            for (_, embedding) in &embeddings {
                if embedding.values.len() != dim {
                    return Err(RuscaError::DimensionMismatch {
                        expected: dim,
                        actual: embedding.values.len(),
                    });
                }
            }
            if self.vector.index.is_none() {
                let params = HnswParams::new(embeddings[0].1.meta.metric);
                self.vector.index = Some(HnswIndex::new(params, dim)?);
                self.vector.metric = Some(embeddings[0].1.meta.metric);
            }
            let vectors: Vec<Vec<f32>> = embeddings
                .iter()
                .map(|(_, embedding)| embedding.values.clone())
                .collect();
            if let Some(index) = self.vector.index.as_mut() {
                index.insert_batch(&vectors)?;
            }
            for (record, _) in &embeddings {
                self.vector.ids.push(record.id);
            }
            self.vector.vectors.extend(vectors);
        }
        for record in records {
            self.index_graph(record);
            self.index_text(record, table);
        }
        Ok(())
    }

    /// Añade las aristas salientes del registro al grafo (sin compilar).
    fn index_graph(&mut self, record: &Record) {
        for edge in &record.edges.out {
            self.add_edge(record.id, edge.node);
        }
    }

    /// Añade solo las aristas salientes cuyo destino es una fila viva (SPEC-0101).
    ///
    /// Args:
    ///     record: Registro vivo del heap.
    ///     live: `RecordId` de las filas vivas de la tabla.
    fn index_graph_restricted(&mut self, record: &Record, live: &BTreeSet<RecordId>) {
        for edge in &record.edges.out {
            if !live.contains(&edge.node) {
                continue;
            }
            self.add_edge(record.id, edge.node);
        }
    }

    /// Registra una arista dirigida `from -> to` en el CSR acumulado.
    ///
    /// Args:
    ///     from: `RecordId` de origen.
    ///     to: `RecordId` de destino.
    fn add_edge(&mut self, from: RecordId, to: RecordId) {
        let from = self.graph.node_id(from);
        let to = self.graph.node_id(to);
        self.graph.graph.add_edge(from, to);
    }

    /// Indexa el escalar de texto de cada columna `TEXT` del esquema.
    fn index_text(&mut self, record: &Record, table: &TableDef) {
        for column in &table.columns {
            if column.col_type != ColumnType::Text {
                continue;
            }
            let Some(ScalarValue::Text(text)) = record.scalars.get(&column.name) else {
                continue;
            };
            self.fts
                .entry(column.name.clone())
                .or_default()
                .insert(record.id, text);
        }
    }

    /// Indica si el registro es raíz (sin aristas entrantes en el grafo).
    fn is_root(&self, id: &RecordId) -> bool {
        self.graph
            .to_node
            .get(id)
            .is_some_and(|node| self.graph.graph.neighbors(*node, Direction::In).is_empty())
    }
}

impl GraphIndex {
    /// Devuelve el `NodeId` de `id`, asignándolo si aún no existe.
    ///
    /// Args:
    ///     id: Identificador de registro referenciado por una arista.
    ///
    /// Returns:
    ///     La numeración densa asignada al registro.
    fn node_id(&mut self, id: RecordId) -> NodeId {
        if let Some(&node) = self.to_node.get(&id) {
            return node;
        }
        let node = self.from_node.len() as NodeId;
        self.from_node.push(id);
        self.to_node.insert(id, node);
        node
    }
}

/// Top-k exacto restringido al filtro sobre el índice HNSW (fallback de post).
///
/// Recupera el corpus completo del índice (`k = ef = n`) y conserva solo los
/// nodos permitidos; equivale a la estrategia `PreFilter` exacta sobre el
/// índice (SPEC-0047) y evita que `PostFilter` pierda vecinos válidos.
///
/// Args:
///     index: Índice HNSW a recorrer.
///     query: Vector de consulta (misma dimensión que el índice).
///     k: Número máximo de resultados.
///     allowed: Ids de nodo permitidos por el filtro `WHERE`.
///
/// Returns:
///     Hasta `k` pares `(id, distancia)` exactos y sonoros.
///
/// Errors:
///     [`RuscaError::DimensionMismatch`] si `query` no coincide con la
///     dimensión del índice.
fn exact_indexed_top_k(
    index: &HnswIndex,
    query: &[f32],
    k: usize,
    allowed: &BTreeSet<u64>,
) -> Result<Vec<(u64, f32)>, RuscaError> {
    let total = index.len();
    if total == 0 {
        return Ok(Vec::new());
    }
    let candidates = index.search(query, total, total)?;
    let mut hits: Vec<(u64, f32)> = candidates
        .into_iter()
        .filter(|(id, _)| allowed.contains(&(*id as u64)))
        .map(|(id, distance)| (id as u64, distance))
        .collect();
    // Desempate estable por id de nodo (mismo criterio que FVS plano); HNSW
    // devuelve las distancias ordenadas pero no fija el orden de los empates.
    hits.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    hits.truncate(k);
    Ok(hits)
}

/// Top-k exacto restringido al filtro con FVS (SPEC-0024).
///
/// Elige la estrategia por selectividad (`s = |allowed| / total`). `PreFilter`
/// e `InFilter` son exactos; `PostFilter` es sonido y, si devuelve menos de `k`
/// ítems, se recalcula con `PreFilter` para no perder vecinos válidos.
///
/// Args:
///     set: Corpus vectorial de la tabla.
///     query: Vector de consulta.
///     k: Número máximo de resultados.
///     allowed: Ids de nodo permitidos por el filtro `WHERE`.
///
/// Returns:
///     Hasta `k` pares `(id, distancia)` ordenados por distancia ascendente.
///
/// Errors:
///     [`RuscaError::DimensionMismatch`] si `query` no coincide con el corpus.
fn fvs_top_k(
    set: &VectorSet,
    query: &[f32],
    k: usize,
    allowed: &BTreeSet<u64>,
) -> Result<Vec<(u64, f32)>, RuscaError> {
    let strategy = choose_strategy(selectivity(allowed.len(), set.len()));
    let hits = search_filtered(set, query, k, allowed, strategy)?;
    if strategy == FvsStrategy::PostFilter && hits.len() < k {
        return search_filtered(set, query, k, allowed, FvsStrategy::PreFilter);
    }
    Ok(hits)
}

impl Database {
    /// Reconstruye los índices en memoria escaneando todas las tablas.
    ///
    /// Se invoca al abrir la base (durabilidad): los índices son derivados del
    /// heap y no se persisten (fuera de alcance de SPEC-0017). También lo usa
    /// [`Database::compact_derived_indexes`] tras el `reap()` (SPEC-0101).
    ///
    /// Indexa **solo** las filas vivas (sin `deleted_tx`) y, en dos pasadas,
    /// añade aristas del CSR únicamente hacia filas vivas: así una fila purgada
    /// no reaparece como nodo huérfano por ser destino de una arista viva.
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] / [`RuscaError::DimensionMismatch`]
    ///     si el heap contiene datos incoherentes con el catálogo.
    pub(crate) fn rebuild_indexes(&mut self) -> Result<(), RuscaError> {
        let catalog = Catalog::load(self)?;
        let mut indexes = BTreeMap::new();
        for name in catalog.table_names() {
            let table = catalog.get(&name)?.clone();
            // Primera pasada: recolecta las filas vivas (SPEC-0101). Las
            // versiones borradas no entran en los índices derivados (SPEC-0022):
            // solo se indexa la versión viva.
            let mut live = BTreeSet::new();
            let mut records = Vec::new();
            for (_, record) in heap_scan(self, &table)? {
                if record.meta.deleted_tx.is_some() {
                    continue;
                }
                live.insert(record.id);
                records.push(record);
            }
            // Segunda pasada: indexa vector/texto y las aristas hacia filas vivas.
            let mut table_indexes = TableIndexes::default();
            for record in &records {
                table_indexes.index_live_record(record, &table, &live)?;
            }
            table_indexes.finalize();
            indexes.insert(name, table_indexes);
        }
        self.indexes = indexes;
        Ok(())
    }

    /// Número de builds del CSR derivado realizados para `table`.
    ///
    /// Sirve para verificar que una escritura por lotes compila el grafo una
    /// sola vez (SPEC-0212, AC-0212-04), no una vez por fila.
    ///
    /// Args:
    ///     table: Nombre de la tabla.
    ///
    /// Returns:
    ///     Contador monótono de builds; `0` si la tabla no tiene índices en
    ///     memoria.
    pub fn index_build_count(&self, table: &str) -> u64 {
        self.indexes.get(table).map_or(0, TableIndexes::build_count)
    }

    /// Reconstruye los índices derivados desde las filas vivas del heap (SPEC-0101).
    ///
    /// **WHAT**: rehace los índices vectorial (HNSW), de grafo (CSR) y de texto
    /// (invertido) de cada tabla a partir de las filas visibles del heap, y
    /// reconstruye el índice primario. **WHY**: tras [`Database::reap`] la purga
    /// física elimina filas del heap, pero los índices derivados en memoria
    /// conservaban sus entradas (vectores, aristas y postings) como huérfanos;
    /// el rebuild los deja con solo las filas vivas. **WHERE**: invocado al
    /// final de [`Database::reap`]; expuesto también para compactar a demanda.
    ///
    /// Reutiliza `rebuild_indexes` y `rebuild_primary_index` (SPEC-0019/0024)
    /// para no duplicar la lógica de reconstrucción. Solo indexa filas sin
    /// `deleted_tx` y aristas hacia filas vivas, de modo que no quedan entradas
    /// de filas purgadas. Es **idempotente**: repetirlo no cambia el resultado
    /// ni los conteos.
    ///
    /// Returns:
    ///     `Ok(())` tras reconstruir los índices.
    ///
    /// Errors:
    ///     [`RuscaError::CorruptManifest`] si el heap o el catálogo son inválidos;
    ///     [`RuscaError::DimensionMismatch`] si un vector rompe la dimensión del
    ///     índice de su tabla.
    pub fn compact_derived_indexes(&mut self) -> Result<(), RuscaError> {
        self.rebuild_indexes()?;
        self.rebuild_primary_index()?;
        Ok(())
    }

    /// Restaura el agua (*watermark*) del gestor MVCC tras reabrir la base.
    ///
    /// Los registros persistidos conservan su `created_tx`/`deleted_tx` de la
    /// sesión anterior, pero [`TxnManager`] arranca en el primer `TxId`. Para
    /// que los commits previos sigan siendo visibles (sin dirty reads) se
    /// reconstruye el conjunto confirmado: se reservan y publican tantos `TxId`
    /// como indique el mayor `created_tx`/`deleted_tx` observado (SPEC-0019).
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] si el catálogo referencia una tabla
    ///     ausente; [`RuscaError::CorruptManifest`] si el heap es inválido.
    pub(crate) fn restore_txn_watermark(&mut self) -> Result<(), RuscaError> {
        let catalog = Catalog::load(self)?;
        let mut max_tx = 0;
        for name in catalog.table_names() {
            let table = catalog.get(&name)?.clone();
            for (_, record) in heap_scan(self, &table)? {
                max_tx = max_tx.max(record.meta.created_tx);
                if let Some(deleted) = record.meta.deleted_tx {
                    max_tx = max_tx.max(deleted);
                }
            }
        }
        for _ in 0..max_tx {
            let tx = self.txn.begin();
            self.txn.commit(tx)?;
        }
        Ok(())
    }

    /// Acceso de solo lectura a los índices de una tabla.
    ///
    /// Args:
    ///     table: Nombre de la tabla.
    ///
    /// Returns:
    ///     Los índices, o `None` si la tabla no tiene entrada en memoria.
    pub(crate) fn table_indexes(&self, table: &str) -> Option<&TableIndexes> {
        self.indexes.get(table)
    }

    /// Busqueda ANN en dos etapas (RaBitQ + re-rank exacto) sobre `table`.
    ///
    /// Args:
    ///     table: Tabla con indice vectorial.
    ///     query: Vector de consulta.
    ///     k: Resultados deseados.
    ///
    /// Returns:
    ///     Hasta `k` pares `(RecordId, distancia)` ordenados por distancia; vacio
    ///     si la tabla no tiene indice vectorial.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si la dimension no coincide.
    pub fn search_vectors_quantized(
        &self,
        table: &str,
        query: &[f32],
        k: usize,
    ) -> Result<Vec<(RecordId, f32)>, RuscaError> {
        match self.table_indexes(table) {
            Some(indexes) => indexes.quantized_vector_search(query, k, 4),
            None => Ok(Vec::new()),
        }
    }

    /// Busqueda filtrada ACORN sobre el HNSW de `table` (SPEC-0172).
    ///
    /// Args:
    ///     table: Tabla con indice vectorial.
    ///     query: Vector de consulta.
    ///     k: Resultados deseados.
    ///     allowed: `RecordId` que cumplen el predicado `WHERE`.
    ///
    /// Returns:
    ///     Hasta `k` pares `(RecordId, distancia)` admitidos.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si la consulta no encaja.
    pub fn search_vectors_filtered(
        &self,
        table: &str,
        query: &[f32],
        k: usize,
        allowed: &BTreeSet<RecordId>,
    ) -> Result<Vec<(RecordId, f32)>, RuscaError> {
        match self.table_indexes(table) {
            Some(indexes) => indexes.acorn_search(query, k, allowed),
            None => Ok(Vec::new()),
        }
    }

    /// KNN binario RaBitQ con oversampling + rescore exacto (SPEC-0171).
    ///
    /// Args:
    ///     table: Tabla con indice vectorial.
    ///     query: Vector de consulta.
    ///     k: Resultados deseados.
    ///     oversample: Factor de candidatos antes del rescore (minimo 1).
    ///
    /// Returns:
    ///     Hasta `k` pares `(RecordId, distancia)` ordenados por distancia.
    ///
    /// Errors:
    ///     [`RuscaError::DimensionMismatch`] si la consulta no encaja.
    pub fn search_vectors_bq(
        &self,
        table: &str,
        query: &[f32],
        k: usize,
        oversample: usize,
    ) -> Result<Vec<(RecordId, f32)>, RuscaError> {
        match self.table_indexes(table) {
            Some(indexes) => indexes.quantized_vector_search(query, k, oversample.max(1)),
            None => Ok(Vec::new()),
        }
    }

    /// Guarda un snapshot binario del indice vectorial de `table` (SPEC-0173).
    ///
    /// El snapshot incluye vectores y adyacencia del nivel base; el mapeo a
    /// `RecordId` se reconstruye desde el heap al reabrir (los ids del snapshot
    /// son posiciones de nodo).
    ///
    /// Args:
    ///     table: Tabla con indice vectorial.
    ///     path: Ruta de destino.
    ///
    /// Returns:
    ///     Numero de nodos escritos (0 si la tabla no tiene indice).
    ///
    /// Errors:
    ///     [`RuscaError::Io`] si la escritura falla.
    pub fn save_vector_snapshot(
        &self,
        table: &str,
        path: impl AsRef<std::path::Path>,
    ) -> Result<usize, RuscaError> {
        let Some(indexes) = self.table_indexes(table) else {
            return Ok(0);
        };
        let snapshot = indexes.vector_snapshot();
        std::fs::write(path, snapshot.save())?;
        Ok(snapshot.len())
    }

    /// Carga un snapshot binario del indice vectorial (SPEC-0173).
    ///
    /// Args:
    ///     path: Ruta del snapshot.
    ///
    /// Returns:
    ///     Snapshot validado, o `None` si el archivo esta corrupto.
    ///
    /// Errors:
    ///     [`RuscaError::Io`] si la lectura falla.
    pub fn load_vector_snapshot(
        &self,
        path: impl AsRef<std::path::Path>,
    ) -> Result<Option<crate::persistent_hnsw::PersistentHnsw>, RuscaError> {
        let bytes = std::fs::read(path)?;
        Ok(crate::persistent_hnsw::PersistentHnsw::load(&bytes))
    }

    /// Reconstruye el índice primario `RecordId -> RowLocator` desde el heap.
    ///
    /// Se invoca al abrir la base (durabilidad, FR-0024-04): el índice primario
    /// es derivado del heap y no se persiste. Solo se indexan las versiones
    /// vivas (sin `deleted_tx`), por lo que un id borrado no reaparece en el
    /// point lookup tras reabrir.
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] si el catálogo referencia una tabla
    ///     ausente; [`RuscaError::CorruptManifest`] si el heap es inválido.
    pub(crate) fn rebuild_primary_index(&mut self) -> Result<(), RuscaError> {
        let catalog = Catalog::load(self)?;
        let mut primary = BTreeMap::new();
        for name in catalog.table_names() {
            let table = catalog.get(&name)?.clone();
            let mut tree = BPlusTree::new(PRIMARY_INDEX_ORDER)?;
            for (locator, record) in heap_scan(self, &table)? {
                if record.meta.deleted_tx.is_some() {
                    continue;
                }
                tree.insert(record.id, locator);
            }
            primary.insert(name, tree);
        }
        self.primary = primary;
        Ok(())
    }

    /// Registra (o actualiza) el localizador de `id` en el índice primario.
    ///
    /// Args:
    ///     table: Tabla dueña de la fila.
    ///     id: Identificador de la fila.
    ///     locator: Localizador físico `(PageId, slot)`.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el orden del B+tree fuese inválido
    ///     (no ocurre con [`PRIMARY_INDEX_ORDER`]).
    pub(crate) fn primary_insert(
        &mut self,
        table: &str,
        id: RecordId,
        locator: RowLocator,
    ) -> Result<(), RuscaError> {
        if !self.primary.contains_key(table) {
            let tree = BPlusTree::new(PRIMARY_INDEX_ORDER)?;
            self.primary.insert(table.to_string(), tree);
        }
        if let Some(tree) = self.primary.get_mut(table) {
            tree.insert(id, locator);
        }
        Ok(())
    }

    /// Localiza en el índice primario el localizador de `id`, si existe.
    ///
    /// Args:
    ///     table: Tabla dueña de la fila.
    ///     id: Identificador buscado.
    ///
    /// Returns:
    ///     El localizador `(PageId, slot)`, o `None` si no hay índice o entrada.
    pub(crate) fn primary_lookup(&self, table: &str, id: &RecordId) -> Option<RowLocator> {
        self.primary
            .get(table)
            .and_then(|tree| tree.get(id))
            .copied()
    }

    /// Retira la entrada de `id` del índice primario (borrado lógico).
    ///
    /// Args:
    ///     table: Tabla dueña de la fila.
    ///     id: Identificador borrado.
    pub(crate) fn primary_remove(&mut self, table: &str, id: &RecordId) {
        if let Some(tree) = self.primary.get_mut(table) {
            tree.remove(id);
        }
    }

    /// Recupera una fila viva por su identificador (point lookup, SPEC-0024).
    ///
    /// Usa el índice primario (B+tree, `O(log n)`); si la tabla no tiene
    /// entrada en el índice, recurre a un scan del heap como *fallback*
    /// documentado. Una fila borrada lógicamente no se devuelve.
    ///
    /// Args:
    ///     table: Nombre de la tabla.
    ///     id: Identificador de la fila.
    ///
    /// Returns:
    ///     `Some(record)` si la fila existe y está viva; `None` en otro caso.
    ///
    /// Errors:
    ///     [`RuscaError::TableNotFound`] si la tabla no existe;
    ///     [`RuscaError::CorruptManifest`] si el heap es inválido.
    pub fn get_record(&mut self, table: &str, id: &RecordId) -> Result<Option<Record>, RuscaError> {
        let definition = Catalog::load(self)?.get(table)?.clone();
        if let Some(locator) = self.primary_lookup(table, id) {
            let record = heap_read(self, locator)?;
            return Ok((record.meta.deleted_tx.is_none()).then_some(record));
        }
        for (_, record) in heap_scan(self, &definition)? {
            if record.id == *id && record.meta.deleted_tx.is_none() {
                return Ok(Some(record));
            }
        }
        Ok(None)
    }

    /// Número de entradas del índice primario de una tabla (0 si no existe).
    ///
    /// Args:
    ///     table: Nombre de la tabla.
    ///
    /// Returns:
    ///     La cardinalidad del B+tree primario.
    pub fn primary_index_len(&self, table: &str) -> usize {
        self.primary.get(table).map_or(0, |tree| tree.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ColumnDef;
    use ruscadb_core::{Embedding, EmbeddingMeta, Metric, RecordMeta, ScalarMap};
    use ruscadb_storage::PageId;

    /// Tabla mínima con una columna `TEXT` (para el índice invertido).
    fn table_def() -> TableDef {
        TableDef {
            name: "t".to_string(),
            columns: vec![ColumnDef {
                name: "name".to_string(),
                col_type: ColumnType::Text,
            }],
            heap_start: PageId(16),
            pages: vec![16],
            row_count: 0,
            indexes: Vec::new(),
        }
    }

    /// Registro con vector (HNSW) y texto (invertido), sin aristas.
    fn sample_record(id: RecordId) -> Record {
        Record {
            id,
            scalars: ScalarMap::from([("name".to_string(), ScalarValue::Text("gato".to_string()))]),
            doc: None,
            edges: ruscadb_core::EdgeSet::default(),
            vector: Some(
                Embedding::new(
                    vec![0.0, 0.0, 0.0],
                    EmbeddingMeta {
                        model_id: "test".to_string(),
                        dim: 3,
                        metric: Metric::L2,
                    },
                )
                .expect("embedding válido"),
            ),
            blob: None,
            meta: RecordMeta::default(),
        }
    }

    /// Registro con un vector concreto (misma tabla/esquema que `sample_record`).
    fn record_with_vector(id: RecordId, vector: Vec<f32>) -> Record {
        let mut record = sample_record(id);
        record.vector = Some(
            Embedding::new(
                vector,
                EmbeddingMeta {
                    model_id: "test".to_string(),
                    dim: 3,
                    metric: Metric::L2,
                },
            )
            .expect("embedding valido"),
        );
        record
    }

    /// SPEC-0171 — la busqueda en dos etapas (RaBitQ + re-rank) devuelve el
    /// vecino mas cercano exacto y no pierde resultados.
    #[test]
    fn quantized_search_matches_exact_l2() {
        let table = table_def();
        let mut indexes = TableIndexes::default();
        // Tres grupos bien separados para que el vecino mas cercano sea inequivoco.
        let vectors: Vec<Vec<f32>> = (0..24)
            .map(|i| {
                let group = (i % 3) as f32 * 10.0;
                vec![group + (i % 4) as f32 * 0.01, group, -group]
            })
            .collect();
        let ids: Vec<RecordId> = vectors.iter().map(|_| RecordId::new()).collect();
        for (id, vector) in ids.iter().zip(&vectors) {
            indexes
                .index_record(&record_with_vector(*id, vector.clone()), &table)
                .expect("index");
        }
        indexes.finalize();

        let query = vec![10.02, 10.0, -10.0];
        let exact = indexes
            .quantized_exact(&query, 5, Metric::L2)
            .expect("exacto");
        let quantized = indexes
            .quantized_vector_search(&query, 5, 4)
            .expect("cuantizado");
        assert_eq!(quantized.len(), 5);
        assert_eq!(
            quantized[0].0, exact[0].0,
            "el re-rank recupera el vecino mas cercano"
        );
        // Las distancias devueltas son exactas (no estimadas).
        for (id, distance) in &quantized {
            let node = indexes
                .vector
                .ids
                .iter()
                .position(|candidate| candidate == id)
                .expect("id indexado");
            let expected =
                ruscadb_vector::distance(Metric::L2, &query, &indexes.vector.vectors[node])
                    .expect("distancia");
            assert!((distance - expected).abs() < 1e-6);
        }

        // k mayor que el corpus: devuelve todo sin duplicar.
        let all = indexes
            .quantized_vector_search(&query, 100, 2)
            .expect("todo");
        assert_eq!(all.len(), vectors.len());
    }

    /// SPEC-0022 — `remove_record` excluye el id de los índices vectorial y de
    /// texto (tombstone) sin afectar a las filas vivas.
    #[test]
    fn test_ac_0022_remove_record_clears_derived_indexes() {
        let table = table_def();
        let victim = RecordId::new();
        let survivor = RecordId::new();
        let mut indexes = TableIndexes::default();
        indexes
            .index_record(&sample_record(victim), &table)
            .expect("index victim");
        indexes
            .index_record(&sample_record(survivor), &table)
            .expect("index survivor");
        indexes.finalize();
        let allowed = BTreeSet::from([victim, survivor]);

        assert_eq!(
            indexes
                .filtered_vector_search(&[0.0, 0.0, 0.0], 2, &allowed)
                .expect("knn")
                .len(),
            2
        );
        assert_eq!(indexes.text_search("name", "gato", 10).len(), 2);

        indexes.remove_record(&sample_record(victim));

        let nearest = indexes
            .filtered_vector_search(&[0.0, 0.0, 0.0], 2, &allowed)
            .expect("knn");
        assert!(
            !nearest.iter().any(|(id, _)| *id == victim)
                && nearest.iter().any(|(id, _)| *id == survivor),
            "HNSW excluye al borrado y conserva al vivo"
        );
        let hits = indexes.text_search("name", "gato", 10);
        assert!(
            !hits.contains(&victim) && hits.contains(&survivor),
            "el índice invertido excluye al borrado y conserva al vivo"
        );
    }

    /// SPEC-0172 — ACORN respeta el filtro y ordena por distancia.
    #[test]
    fn acorn_search_respects_allowed() {
        let table = table_def();
        let mut indexes = TableIndexes::default();
        let vectors: Vec<Vec<f32>> = (0..12).map(|i| vec![i as f32, 0.0, 0.0]).collect();
        let ids: Vec<RecordId> = vectors.iter().map(|_| RecordId::new()).collect();
        for (id, vector) in ids.iter().zip(&vectors) {
            indexes
                .index_record(&record_with_vector(*id, vector.clone()), &table)
                .expect("index");
        }
        indexes.finalize();
        let allowed: BTreeSet<RecordId> = ids.iter().step_by(2).copied().collect();
        let results = indexes
            .acorn_search(&[0.0, 0.0, 0.0], 3, &allowed)
            .expect("acorn");
        assert!(!results.is_empty());
        assert!(results.iter().all(|(id, _)| allowed.contains(id)));
        assert!(
            results.windows(2).all(|pair| pair[0].1 <= pair[1].1),
            "ordenado por distancia"
        );
    }

    /// SPEC-0173 — el snapshot del HNSW hace round-trip con vectores y vecinos.
    #[test]
    fn vector_snapshot_roundtrip() {
        let table = table_def();
        let mut indexes = TableIndexes::default();
        let ids: Vec<RecordId> = (0..6).map(|_| RecordId::new()).collect();
        for (index, id) in ids.iter().enumerate() {
            indexes
                .index_record(
                    &record_with_vector(*id, vec![index as f32, 1.0, 0.0]),
                    &table,
                )
                .expect("index");
        }
        indexes.finalize();
        let snapshot = indexes.vector_snapshot();
        assert_eq!(snapshot.len(), 6);
        let bytes = snapshot.save();
        let restored = crate::persistent_hnsw::PersistentHnsw::load(&bytes).expect("load");
        assert_eq!(restored.len(), 6);
        assert_eq!(restored.dimension, 3);
    }
}
