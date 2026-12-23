//! Fuzzy scoring para FTS (SPEC-0123): BM25 + Levenshtein.

use crate::fts_advanced::FuzzyMatcher;

/// Scorer fuzzy que combina BM25 con distancia de edición.
#[derive(Debug, Clone, Copy, Default)]
pub struct FuzzyScorer;

impl FuzzyScorer {
    /// Calcula un score fuzzy combinado.
    ///
    /// `bm25_score`: score BM25 del documento.
    /// `query_term`: término de bÃºsqueda.
    /// `doc_term`: término del documento.
    /// `fuzzy_weight`: peso del componente fuzzy (0.0 a 1.0).
    pub fn score(bm25_score: f64, query_term: &str, doc_term: &str, fuzzy_weight: f64) -> f64 {
        let distance = FuzzyMatcher::levenshtein(query_term, doc_term) as f64;
        let max_len = query_term.chars().count().max(doc_term.chars().count()) as f64;
        let similarity = if max_len == 0.0 {
            1.0
        } else {
            (1.0 - distance / max_len).clamp(0.0, 1.0)
        };
        let fuzzy_component = similarity * fuzzy_weight;
        let bm25_component = bm25_score * (1.0 - fuzzy_weight);
        bm25_component + fuzzy_component
    }

    /// Ranking de documentos por score fuzzy (mayor a menor).
    pub fn rank(
        documents: &[(f64, &str, &str)],
        query: &str,
        fuzzy_weight: f64,
    ) -> Vec<(usize, f64)> {
        let mut scored: Vec<(usize, f64)> = documents
            .iter()
            .enumerate()
            .map(|(i, (bm25, doc_term, _))| (i, Self::score(*bm25, query, doc_term, fuzzy_weight)))
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // @spec AC-0123-01
    fn test_ac_0123_01_fuzzy_score() {
        // Documento exacto: score alto
        let exact = FuzzyScorer::score(1.0, "hello", "hello", 0.5);
        // Documento fuzzy: score menor
        let fuzzy = FuzzyScorer::score(1.0, "hello", "hallo", 0.5);
        assert!(exact > fuzzy, "documento exacto debe tener score mayor");
    }

    #[test]
    fn test_fuzzy_rank() {
        let docs = vec![
            (1.0, "hello", "d1"),
            (0.5, "hallo", "d2"),
            (0.8, "world", "d3"),
        ];
        let ranking = FuzzyScorer::rank(&docs, "hello", 0.3);
        assert_eq!(ranking[0].0, 0, "documento exacto debe ser primero");
    }

    /// AC-0264-01: el comportamiento ASCII previo no cambia.
    #[test] // @spec AC-0264-01
    fn test_ac_0264_01_ascii_intacto() {
        let exact = FuzzyScorer::score(1.0, "hello", "hello", 1.0);
        assert!((exact - 1.0).abs() < 1e-12, "exacto = {exact}");
        let fuzzy = FuzzyScorer::score(0.0, "hello", "hallo", 1.0);
        assert!((fuzzy - 0.8).abs() < 1e-12, "fuzzy = {fuzzy}");
        assert!(exact > fuzzy);
    }

    /// AC-0264-02: la similitud normaliza por caracteres, no por bytes.
    #[test] // @spec AC-0264-02
    fn test_ac_0264_02_unicode_por_caracteres() {
        // "café" son 4 caracteres (5 bytes); distancia 1 => 1 - 1/4 = 0.75.
        let value = FuzzyScorer::score(0.0, "café", "cafe", 1.0);
        assert!((value - 0.75).abs() < 1e-12, "similitud = {value}");
        // Misma longitud en caracteres, distinta en bytes.
        let accented = FuzzyScorer::score(0.0, "año", "ano", 1.0);
        assert!(
            (accented - 2.0 / 3.0).abs() < 1e-12,
            "similitud = {accented}"
        );
    }

    /// AC-0264-03: la similitud queda siempre en `[0, 1]`.
    #[test] // @spec AC-0264-03
    fn test_ac_0264_03_similitud_acotada() {
        let pairs = [
            ("", ""),
            ("abc", ""),
            ("", "abc"),
            ("abc", "xyz"),
            ("ñ", "n"),
            ("日本語", "日本"),
            ("🙂", "🙃"),
            ("hello", "hello"),
        ];
        for (query, doc) in pairs {
            let similarity = FuzzyScorer::score(0.0, query, doc, 1.0);
            assert!(
                (0.0..=1.0).contains(&similarity),
                "{query:?} vs {doc:?} => {similarity}"
            );
        }
        assert!((FuzzyScorer::score(0.0, "", "", 1.0) - 1.0).abs() < 1e-12);
        assert!((FuzzyScorer::score(0.0, "abc", "abc", 1.0) - 1.0).abs() < 1e-12);
        assert!((FuzzyScorer::score(0.0, "abc", "xyz", 1.0)).abs() < 1e-12);
    }

    /// AC-0264-04: no queda una copia local de la distancia.
    #[test] // @spec AC-0264-04
    fn test_ac_0264_04_sin_copia_local() {
        let source = include_str!("fts_scoring.rs");
        let local_fn = concat!("fn ", "levenshtein");
        assert!(
            !source.contains(local_fn),
            "fts_scoring no debe definir su propia distancia"
        );
        let shared = concat!("FuzzyMatcher::", "levenshtein");
        assert!(
            source.contains(shared),
            "debe reutilizar la distancia de fts_advanced"
        );
    }
}
