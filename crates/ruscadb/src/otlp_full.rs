//! Observabilidad OTLP completa (SPEC-0242): exportadores HTTP/gRPC con cola
//! acotada, histogramas por operador y fallo cerrado sin panics.

use std::collections::BTreeMap;

/// Span mínimo exportable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    /// Nombre del span/operación.
    pub name: String,
    /// Id de traza.
    pub trace_id: u64,
    /// Inicio en nanosegundos lógicos.
    pub start_ns: u64,
    /// Duración en nanosegundos.
    pub dur_ns: u64,
}

/// Histograma de latencias con percentiles exactos.
#[derive(Debug, Default, Clone)]
pub struct Histogram {
    samples: Vec<u64>,
}

impl Histogram {
    /// Registra una muestra en nanosegundos.
    pub fn record(&mut self, nanos: u64) {
        self.samples.push(nanos);
    }

    /// Número de muestras.
    pub fn count(&self) -> usize {
        self.samples.len()
    }

    fn percentile(&self, p: f64) -> u64 {
        if self.samples.is_empty() {
            return 0;
        }
        let mut sorted = self.samples.clone();
        sorted.sort_unstable();
        let index = ((sorted.len() as f64 * p).ceil() as usize)
            .saturating_sub(1)
            .min(sorted.len() - 1);
        sorted[index]
    }

    /// `(p50, p95, p99)` en nanosegundos.
    pub fn quantiles(&self) -> (u64, u64, u64) {
        (
            self.percentile(0.50),
            self.percentile(0.95),
            self.percentile(0.99),
        )
    }
}

/// Métricas por operador (`scan`, `join`, `agg`, `sort`, `knn`).
#[derive(Debug, Default)]
pub struct OperatorMetrics {
    /// Histogramas indexados por nombre de operador.
    pub operators: BTreeMap<String, Histogram>,
}

impl OperatorMetrics {
    /// Registra la duración de una operación.
    pub fn record(&mut self, operator: &str, nanos: u64) {
        self.operators
            .entry(operator.to_string())
            .or_default()
            .record(nanos);
    }

    /// `(p50, p95, p99)` de un operador.
    pub fn quantiles(&self, operator: &str) -> (u64, u64, u64) {
        self.operators
            .get(operator)
            .map(Histogram::quantiles)
            .unwrap_or((0, 0, 0))
    }
}

fn escape_json(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Codifica spans como payload OTLP/HTTP JSON.
pub fn encode_otlp_http(spans: &[Span]) -> String {
    let items: Vec<String> = spans
        .iter()
        .map(|span| {
            format!(
                "{{\"name\":\"{}\",\"traceId\":{},\"startTimeUnixNano\":{},\"endTimeUnixNano\":{}}}",
                escape_json(&span.name),
                span.trace_id,
                span.start_ns,
                span.start_ns.saturating_add(span.dur_ns)
            )
        })
        .collect();
    format!(
        "{{\"resourceSpans\":[{{\"scopeSpans\":[{{\"spans\":[{}]}}]}}]}}",
        items.join(",")
    )
}

/// Extrae los nombres de spans de un payload OTLP/HTTP JSON.
pub fn decode_otlp_http_names(payload: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = payload;
    while let Some(index) = rest.find("\"name\":\"") {
        rest = &rest[index + 8..];
        if let Some(end) = rest.find('"') {
            names.push(rest[..end].to_string());
            rest = &rest[end + 1..];
        }
    }
    names
}

/// Codifica un mensaje gRPC length-prefixed (4 B big-endian + JSON OTLP).
pub fn encode_otlp_grpc(spans: &[Span]) -> Vec<u8> {
    let payload = encode_otlp_http(spans);
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload.as_bytes());
    frame
}

/// Decodifica un frame gRPC y devuelve los nombres de spans.
pub fn decode_otlp_grpc_names(frame: &[u8]) -> Result<Vec<String>, String> {
    if frame.len() < 4 {
        return Err("otlp grpc: frame truncado".to_string());
    }
    let len = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
    if frame.len() != 4 + len {
        return Err("otlp grpc: longitud invalida".to_string());
    }
    let payload = std::str::from_utf8(&frame[4..]).map_err(|e| format!("otlp grpc utf8: {e}"))?;
    Ok(decode_otlp_http_names(payload))
}

/// Exportador OTLP con cola acotada y modo fail-closed.
#[derive(Debug)]
pub struct OtlpExporter {
    enabled: bool,
    capacity: usize,
    queue: Vec<Vec<u8>>,
    dropped: u64,
    last_error: Option<String>,
}

impl OtlpExporter {
    /// Crea un exportador (apagado por defecto).
    pub fn new(enabled: bool, capacity: usize) -> Self {
        Self {
            enabled,
            capacity: capacity.max(1),
            queue: Vec::new(),
            dropped: 0,
            last_error: None,
        }
    }

    /// Encola spans para exportar; no bloquea ni paniquea si está apagado.
    ///
    /// Errors:
    ///     Texto si el exportador está apagado o la cola está llena.
    pub fn export(&mut self, spans: &[Span]) -> Result<(), String> {
        if !self.enabled {
            self.last_error = Some("exporter deshabilitado".to_string());
            return Err("exporter deshabilitado".to_string());
        }
        if self.queue.len() + spans.len() > self.capacity {
            self.dropped += 1;
            self.last_error = Some("cola OTLP llena (drop acotado)".to_string());
            return Err("cola OTLP llena".to_string());
        }
        self.queue.push(encode_otlp_grpc(spans));
        Ok(())
    }

    /// Cola actual.
    pub fn queue_len(&self) -> usize {
        self.queue.len()
    }

    /// Último error registrado.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn sample_spans() -> Vec<Span> {
        vec![
            Span {
                name: "query".into(),
                trace_id: 7,
                start_ns: 100,
                dur_ns: 50,
            },
            Span {
                name: "scan".into(),
                trace_id: 7,
                start_ns: 110,
                dur_ns: 20,
            },
        ]
    }

    // @spec AC-0242-01
    #[test]
    fn test_ac_0242_01_otlp_http_roundtrip() {
        let spans = sample_spans();
        let payload = encode_otlp_http(&spans);
        assert!(payload.contains("resourceSpans"));
        assert!(payload.contains("\"name\":\"query\""));
        assert_eq!(decode_otlp_http_names(&payload), vec!["query", "scan"]);
    }

    // @spec AC-0242-02
    #[test]
    fn test_ac_0242_02_otlp_grpc_roundtrip() {
        let spans = sample_spans();
        let frame = encode_otlp_grpc(&spans);
        let names = decode_otlp_grpc_names(&frame).expect("frame valido");
        assert_eq!(names, vec!["query", "scan"]);
        assert!(decode_otlp_grpc_names(&frame[..2]).is_err());
        assert!(decode_otlp_grpc_names(&frame[..frame.len() - 1]).is_err());
    }

    // @spec AC-0242-03
    #[test]
    fn test_ac_0242_03_per_operator_histograms() {
        let mut metrics = OperatorMetrics::default();
        for i in 1..=100u64 {
            metrics.record("scan", i * 10);
            metrics.record("join", i * 20);
        }
        let (s50, s95, s99) = metrics.quantiles("scan");
        let (j50, j95, j99) = metrics.quantiles("join");
        assert_eq!(s50, 500);
        assert_eq!(s95, 950);
        assert_eq!(s99, 990);
        assert_eq!(j50, 1000);
        assert_eq!(j95, 1900);
        assert_eq!(j99, 1980);
        assert_eq!(metrics.quantiles("knn"), (0, 0, 0));
    }

    // @spec AC-0242-04
    #[test]
    fn test_ac_0242_04_exporter_fail_closed() {
        let spans = sample_spans();
        let mut disabled = OtlpExporter::new(false, 2);
        assert!(disabled.export(&spans).is_err());
        assert!(disabled.last_error().is_some());
        assert_eq!(disabled.queue_len(), 0);
        let mut enabled = OtlpExporter::new(true, 2);
        assert!(enabled.export(&spans).is_ok());
        assert_eq!(enabled.queue_len(), 1);
        assert!(enabled.export(&spans).is_err(), "cola llena sin crecer");
        assert_eq!(enabled.queue_len(), 1);
        assert!(enabled.dropped == 1);
    }
}
