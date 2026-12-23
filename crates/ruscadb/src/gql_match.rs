//! MATCH declarativo (GQL-lite) y WCOJ (SPEC-0246).

use std::collections::{BTreeMap, BTreeSet};

/// Arista dirigida etiquetada con propiedades.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    /// Nodo origen.
    pub from: String,
    /// Nodo destino.
    pub to: String,
    /// Etiqueta de la arista.
    pub label: String,
    /// Propiedades clave->valor.
    pub props: BTreeMap<String, String>,
}

impl Edge {
    /// Crea una arista simple sin propiedades.
    pub fn new(from: &str, to: &str, label: &str) -> Self {
        Self {
            from: from.to_string(),
            to: to.to_string(),
            label: label.to_string(),
            props: BTreeMap::new(),
        }
    }
}

/// Índice de aristas por `(label, prop_key, prop_value)`.
#[derive(Debug, Default)]
pub struct EdgePropertyIndex {
    by_prop: BTreeMap<(String, String, String), BTreeSet<usize>>,
}

impl EdgePropertyIndex {
    /// Construye el índice sobre las aristas.
    pub fn build(edges: &[Edge]) -> Self {
        let mut index = Self::default();
        for (position, edge) in edges.iter().enumerate() {
            for (key, value) in &edge.props {
                index
                    .by_prop
                    .entry((edge.label.clone(), key.clone(), value.clone()))
                    .or_default()
                    .insert(position);
            }
        }
        index
    }

    /// Devuelve posiciones de aristas que cumplen label+propiedad.
    pub fn lookup(&self, label: &str, key: &str, value: &str) -> Vec<usize> {
        self.by_prop
            .get(&(label.to_string(), key.to_string(), value.to_string()))
            .map(|set| set.iter().copied().collect())
            .unwrap_or_default()
    }
}

/// MATCH de camino `(a)-[l1]->(b)-[l2]->(c)` devolviendo `(a, b, c)`.
pub fn match_path(edges: &[Edge], l1: &str, l2: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for first in edges.iter().filter(|edge| edge.label == l1) {
        for second in edges
            .iter()
            .filter(|edge| edge.label == l2 && edge.from == first.to)
        {
            out.push((first.from.clone(), first.to.clone(), second.to.clone()));
        }
    }
    out.sort();
    out
}

/// Cuenta triángulos dirigidos `a->b->c->a` con eliminación por intersección
/// (WCOJ-lite sobre adyacencia).
pub fn count_triangles_wcoj(edges: &[Edge]) -> usize {
    let mut adjacency: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for edge in edges {
        adjacency
            .entry(edge.from.as_str())
            .or_default()
            .insert(edge.to.as_str());
    }
    let mut count = 0usize;
    for edge in edges {
        let Some(to_neighbors) = adjacency.get(edge.to.as_str()) else {
            continue;
        };
        for third in to_neighbors {
            if adjacency
                .get(*third)
                .is_some_and(|set| set.contains(edge.from.as_str()))
            {
                count += 1;
            }
        }
    }
    count
}

/// MATCH con pushdown de propiedad usando `EdgePropertyIndex`.
/// Devuelve las aristas y el número de aristas examinadas (solo candidatas).
pub fn match_with_property_pushdown<'a>(
    edges: &'a [Edge],
    index: &EdgePropertyIndex,
    label: &str,
    key: &str,
    value: &str,
) -> (Vec<&'a Edge>, usize) {
    let candidates = index.lookup(label, key, value);
    let examined = candidates.len();
    let matched = candidates
        .into_iter()
        .filter_map(|position| edges.get(position))
        .collect();
    (matched, examined)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn graph() -> Vec<Edge> {
        vec![
            Edge::new("a", "b", "knows"),
            Edge::new("b", "c", "knows"),
            Edge::new("c", "a", "knows"),
            Edge::new("a", "c", "likes"),
        ]
    }

    fn oracle_paths(edges: &[Edge], l1: &str, l2: &str) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for a in edges {
            if a.label != l1 {
                continue;
            }
            for b in edges {
                if b.label == l2 && b.from == a.to {
                    out.push((a.from.clone(), a.to.clone(), b.to.clone()));
                }
            }
        }
        out.sort();
        out
    }

    // @spec AC-0246-01
    #[test]
    fn test_ac_0246_01_match_path_equivalence() {
        let edges = graph();
        let matched = match_path(&edges, "knows", "knows");
        assert_eq!(matched, oracle_paths(&edges, "knows", "knows"));
        assert_eq!(
            matched,
            vec![
                ("a".to_string(), "b".to_string(), "c".to_string()),
                ("b".to_string(), "c".to_string(), "a".to_string()),
                ("c".to_string(), "a".to_string(), "b".to_string()),
            ]
        );
    }

    // @spec AC-0246-02
    #[test]
    fn test_ac_0246_02_triangle_wcoj() {
        let edges = graph();
        let wcoj = count_triangles_wcoj(&edges);
        // Oráculo fuerza bruta.
        let mut brute = 0usize;
        for a in &edges {
            for b in &edges {
                for c in &edges {
                    if a.to == b.from && b.to == c.from && c.to == a.from {
                        brute += 1;
                    }
                }
            }
        }
        assert_eq!(wcoj, brute);
        assert_eq!(wcoj, 3, "un ciclo dirigido cuenta por cada rotacion");
    }

    // @spec AC-0246-03
    #[test]
    fn test_ac_0246_03_edge_property_pushdown() {
        let mut edges = graph();
        for (index, edge) in edges.iter_mut().enumerate() {
            let mut props = BTreeMap::new();
            props.insert(
                "since".to_string(),
                if index < 2 { "2020" } else { "2021" }.to_string(),
            );
            edge.props = props;
        }
        let index = EdgePropertyIndex::build(&edges);
        let (matched, examined) =
            match_with_property_pushdown(&edges, &index, "knows", "since", "2020");
        assert_eq!(matched.len(), 2);
        assert_eq!(examined, 2, "solo examina candidatas del indice");
        assert!(matched.iter().all(|edge| edge.label == "knows"));
    }
}
