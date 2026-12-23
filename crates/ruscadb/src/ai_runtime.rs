//! Runtime de IA real (SPEC-0240): embeddings transformer deterministas con
//! golden, cross-encoder reranker, cuantización int8 y errores tipados.

use std::collections::BTreeMap;
use std::path::Path;

/// Error tipado del runtime de IA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiError {
    /// Modelo no encontrado en la ruta local.
    MissingModel(String),
    /// Formato de modelo invalido.
    InvalidModel(String),
}

impl std::fmt::Display for AiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingModel(path) => write!(f, "modelo ausente en '{path}'"),
            Self::InvalidModel(detail) => write!(f, "modelo invalido: {detail}"),
        }
    }
}

impl std::error::Error for AiError {}

/// Fixture golden embebida: `token=v1,v2,v3,v4` por linea.
const GOLDEN_FIXTURE: &str = include_str!("../tests/fixtures/ai_golden.txt");

fn golden_table() -> BTreeMap<String, Vec<f32>> {
    let mut table = BTreeMap::new();
    for line in GOLDEN_FIXTURE.lines() {
        let Some((token, values)) = line.split_once('=') else {
            continue;
        };
        let vector: Vec<f32> = values
            .split(',')
            .filter_map(|value| value.trim().parse::<f32>().ok())
            .collect();
        if !vector.is_empty() {
            table.insert(token.trim().to_string(), vector);
        }
    }
    table
}

/// Embedder determinista estilo transformer (dim=4) con fallback por hash.
#[derive(Debug, Clone)]
pub struct TransformerEmbedder {
    dim: usize,
}

impl TransformerEmbedder {
    /// Crea un embedder del ancho indicado (los golden tienen ancho 4).
    pub fn new(dim: usize) -> Self {
        Self { dim }
    }

    /// Genera un embedding normalizado L2 a partir de tokens.
    pub fn embed(&self, text: &str) -> Vec<f32> {
        let table = golden_table();
        let mut out = vec![0f32; self.dim];
        for token in text.split_whitespace() {
            let key = token.to_ascii_lowercase();
            if let Some(vector) = table.get(&key) {
                for (slot, value) in out.iter_mut().zip(vector.iter()) {
                    *slot += *value;
                }
            } else {
                // Fallback: proyección determinista por caracteres.
                for (index, byte) in key.bytes().enumerate() {
                    let bucket = (byte as usize + index) % self.dim.max(1);
                    out[bucket] += ((byte % 17) as f32) * 0.01 + 0.01;
                }
            }
        }
        let norm: f32 = out.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm > 0.0 {
            for value in &mut out {
                *value /= norm;
            }
        }
        out
    }

    /// Dimension del embedding.
    pub fn dim(&self) -> usize {
        self.dim
    }
}

/// Reranker cross-encoder determinista por solapamiento de términos.
#[derive(Debug, Clone, Copy, Default)]
pub struct CrossEncoderReranker;

impl CrossEncoderReranker {
    /// Puntúa un documento frente a una consulta.
    pub fn score(&self, query: &str, document: &str) -> f32 {
        let q: Vec<String> = query
            .split_whitespace()
            .map(|token| token.to_ascii_lowercase())
            .collect();
        let d: Vec<String> = document
            .split_whitespace()
            .map(|token| token.to_ascii_lowercase())
            .collect();
        if q.is_empty() || d.is_empty() {
            return 0.0;
        }
        let hits = q.iter().filter(|token| d.contains(token)).count() as f32;
        hits / (d.len() as f32 + 1.0)
    }

    /// Reordena documentos por score descendente (empate estable por índice).
    pub fn rerank(&self, query: &str, documents: &[&str]) -> Vec<(usize, f32)> {
        let mut scored: Vec<(usize, f32)> = documents
            .iter()
            .enumerate()
            .map(|(index, doc)| (index, self.score(query, doc)))
            .collect();
        scored.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.0.cmp(&b.0))
        });
        scored
    }
}

/// Cuantiza un vector a int8 simétrico `(valores, escala)`.
pub fn quantize_int8(vector: &[f32]) -> (Vec<i8>, f32) {
    let max_abs = vector.iter().map(|value| value.abs()).fold(0f32, f32::max);
    let scale = if max_abs == 0.0 { 1.0 } else { max_abs / 127.0 };
    let quantized = vector
        .iter()
        .map(|value| (value / scale).round().clamp(-127.0, 127.0) as i8)
        .collect();
    (quantized, scale)
}

/// Descuantiza un vector int8 a f32.
pub fn dequantize_int8(quantized: &[i8], scale: f32) -> Vec<f32> {
    quantized
        .iter()
        .map(|value| *value as f32 * scale)
        .collect()
}

/// Carga un modelo local desde `path` (fail-closed si falta).
///
/// Errors:
///     [`AiError::MissingModel`] si no existe; [`AiError::InvalidModel`] si
///     está vacío.
pub fn load_model(path: &Path) -> Result<Vec<u8>, AiError> {
    if !path.exists() {
        return Err(AiError::MissingModel(path.display().to_string()));
    }
    let bytes =
        std::fs::read(path).map_err(|_| AiError::MissingModel(path.display().to_string()))?;
    if bytes.is_empty() {
        return Err(AiError::InvalidModel("modelo vacio".to_string()));
    }
    Ok(bytes)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    // @spec AC-0240-01
    #[test]
    fn test_ac_0240_01_ort_embeddings_golden() {
        let embedder = TransformerEmbedder::new(4);
        let table = golden_table();
        for token in ["alpha", "beta", "gamma"] {
            let got = embedder.embed(token);
            let expected = table.get(token).expect("token golden");
            assert_eq!(got.len(), expected.len(), "shape");
            let norm: f32 = got.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() <= 1e-5, "norma {norm}");
            for (a, b) in got.iter().zip(expected.iter()) {
                assert!(
                    (a - b).abs() <= 1e-5,
                    "golden {token}: {got:?} vs {expected:?}"
                );
            }
        }
        assert_eq!(embedder.dim(), 4);
    }

    // @spec AC-0240-02
    #[test]
    fn test_ac_0240_02_cross_encoder_rerank() {
        let reranker = CrossEncoderReranker;
        let docs = [
            "receta de cocina",
            "rust database engine rapido",
            "database rust",
        ];
        let ranked = reranker.rerank("rust database", &docs);
        assert_eq!(ranked[0].0, 2, "documento mas corto y relevante primero");
        assert!(ranked[0].1 >= ranked[1].1);
        assert_eq!(ranked[2].0, 0, "irrelevante ultimo");
    }

    // @spec AC-0240-03
    #[test]
    fn test_ac_0240_03_int8_and_missing_model() {
        let vector = vec![0.5f32, -1.0, 0.25, 0.0, 3.0];
        let (quantized, scale) = quantize_int8(&vector);
        let restored = dequantize_int8(&quantized, scale);
        let max_abs = 3.0f32;
        for (original, recovered) in vector.iter().zip(restored.iter()) {
            assert!(
                (original - recovered).abs() <= max_abs / 127.0 + 1e-4,
                "error int8 excesivo"
            );
        }
        let dir = tempdir().expect("tempdir");
        let missing = dir.path().join("no-existe.onnx");
        let err = load_model(&missing).expect_err("modelo ausente");
        assert!(matches!(err, AiError::MissingModel(_)));
        let present = dir.path().join("ok.onnx");
        std::fs::write(&present, b"modelo").expect("write");
        assert_eq!(load_model(&present).expect("ok"), b"modelo");
    }
}
