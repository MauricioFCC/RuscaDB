//! Spans OTLP y gates SLO (SPEC-0256).
//!
//! Buffer de spans opcional por base de datos (OFF por defecto) con tope en
//! memoria, exportación OTLP/JSON serializable y evaluador determinista de SLO
//! (p99 y tasa de error). Sin red ni dependencias nuevas.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use ruscadb_core::RuscaError;

use crate::database::{Database, DbConfig};

/// Span recolectado por el buffer opcional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectedSpan {
    /// Id de traza (generado determinísticamente por collector).
    pub trace_id: String,
    /// Id de span.
    pub span_id: String,
    /// Nombre de la operación.
    pub name: String,
    /// Duración en milisegundos.
    pub duration_ms: u64,
    /// Atributos de la operación.
    pub attributes: BTreeMap<String, String>,
}

/// Buffer acotado de spans (se descartan los excedentes con contador).
#[derive(Debug)]
pub struct SpanCollector {
    capacity: usize,
    spans: Vec<CollectedSpan>,
    dropped: u64,
    next_id: u64,
    trace_id: String,
}

impl SpanCollector {
    /// Crea un collector con capacidad máxima de spans.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            spans: Vec::new(),
            dropped: 0,
            next_id: 1,
            trace_id: "7a3f9c2b1e4d4a10".to_string(),
        }
    }

    /// Registra un span; `false` si el buffer está lleno (se descarta).
    pub fn record(
        &mut self,
        name: &str,
        duration_ms: u64,
        attributes: BTreeMap<String, String>,
    ) -> bool {
        if self.spans.len() >= self.capacity {
            self.dropped += 1;
            return false;
        }
        let span_id = format!("{:016x}", self.next_id);
        self.next_id += 1;
        self.spans.push(CollectedSpan {
            trace_id: self.trace_id.clone(),
            span_id,
            name: name.to_string(),
            duration_ms,
            attributes,
        });
        true
    }

    /// Spans recolectados.
    pub fn spans(&self) -> &[CollectedSpan] {
        &self.spans
    }

    /// Vacía y devuelve los spans acumulados.
    pub fn drain(&mut self) -> Vec<CollectedSpan> {
        std::mem::take(&mut self.spans)
    }

    /// Spans descartados por exceder la capacidad.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Serializa los spans al shape OTLP/JSON (`resourceSpans`/`scopeSpans`).
    pub fn export_otlp(&self, service: &str) -> String {
        let mut body = Vec::new();
        for span in &self.spans {
            let attrs: Vec<String> = span
                .attributes
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{{\"key\":\"{}\",\"value\":{{\"stringValue\":\"{}\"}}}}",
                        escape(key),
                        escape(value)
                    )
                })
                .collect();
            body.push(format!(
                "{{\"traceId\":\"{}\",\"spanId\":\"{}\",\"name\":\"{}\",\"startTimeUnixNano\":\"{}\",\"endTimeUnixNano\":\"{}\",\"attributes\":[{}]}}",
                escape(&span.trace_id),
                escape(&span.span_id),
                escape(&span.name),
                span.duration_ms.saturating_mul(1_000_000),
                span.duration_ms.saturating_mul(1_000_000),
                attrs.join(",")
            ));
        }
        format!(
            "{{\"resourceSpans\":[{{\"resource\":{{\"attributes\":[{{\"key\":\"service.name\",\"value\":{{\"stringValue\":\"{}\"}}}}]}},\"scopeSpans\":[{{\"scope\":{{\"name\":\"ruscadb\"}},\"spans\":[{}]}}]}}]}}",
            escape(service),
            body.join(",")
        )
    }
}

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Handle clonable al buffer de spans de una base.
pub type SpanHandle = Arc<Mutex<SpanCollector>>;

/// Crea un handle de collector con la capacidad dada.
pub fn new_span_handle(capacity: usize) -> SpanHandle {
    Arc::new(Mutex::new(SpanCollector::new(capacity)))
}

/// Guard RAII que registra un span al caer (incluso por error temprano).
#[derive(Debug)]
pub struct SpanGuard {
    handle: SpanHandle,
    name: String,
    attributes: BTreeMap<String, String>,
    started: Instant,
}

impl Drop for SpanGuard {
    /// Registra la duración transcurrida en el collector.
    fn drop(&mut self) {
        let duration_ms = self.started.elapsed().as_millis() as u64;
        if let Ok(mut collector) = self.handle.lock() {
            collector.record(&self.name, duration_ms, self.attributes.clone());
        }
    }
}

impl Database {
    /// Activa el buffer de spans en esta base y devuelve su handle.
    ///
    /// Args:
    ///     capacity: Número máximo de spans retenidos.
    ///
    /// Returns:
    ///     Handle clonable para leer/exportar los spans.
    pub fn enable_span_collector(&mut self, capacity: usize) -> SpanHandle {
        let handle = new_span_handle(capacity);
        self.span_collector = Some(Arc::clone(&handle));
        handle
    }

    /// Handle del buffer de spans si está configurado.
    pub fn span_handle(&self) -> Option<SpanHandle> {
        self.span_collector.clone()
    }

    /// Abre la base y habilita el buffer de spans grabando el span `open`.
    ///
    /// Args:
    ///     config: Configuración de apertura.
    ///     capacity: Capacidad del buffer de spans.
    ///
    /// Returns:
    ///     La base abierta y el handle del buffer.
    ///
    /// Errors:
    ///     Las de [`Database::open`].
    pub fn open_with_spans(
        config: DbConfig,
        capacity: usize,
    ) -> Result<(Self, SpanHandle), RuscaError> {
        let started = Instant::now();
        let mut database = Self::open(config)?;
        let handle = database.enable_span_collector(capacity);
        let mut attributes = BTreeMap::new();
        attributes.insert("operation".to_string(), "open".to_string());
        if let Ok(mut collector) = handle.lock() {
            collector.record("open", started.elapsed().as_millis() as u64, attributes);
        }
        Ok((database, handle))
    }

    /// Crea un guard de span si el collector está activo (O(1) si no).
    pub(crate) fn span_guard(&self, name: &str, attrs: &[(&str, &str)]) -> Option<SpanGuard> {
        let handle = self.span_collector.clone()?;
        let mut attributes = BTreeMap::new();
        attributes.insert("operation".to_string(), name.to_string());
        for (key, value) in attrs {
            attributes.insert((*key).to_string(), (*value).to_string());
        }
        Some(SpanGuard {
            handle,
            name: name.to_string(),
            attributes,
            started: Instant::now(),
        })
    }
}

/// Gate SLO determinista sobre duraciones y errores.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SloGate {
    /// Umbral máximo del percentil 99 en milisegundos.
    pub max_p99_ms: u64,
    /// Tasa máxima de error permitida (0.0..=1.0).
    pub max_error_rate: f64,
}

/// Veredicto tipado de un gate SLO.
#[derive(Debug, Clone, PartialEq)]
pub enum SloVerdict {
    /// Cumple los umbrales.
    Pass {
        /// p99 observado en ms.
        p99_ms: u64,
        /// Tasa de error observada.
        error_rate: f64,
    },
    /// No cumple; incluye motivo accionable.
    Fail {
        /// p99 observado en ms.
        p99_ms: u64,
        /// Tasa de error observada.
        error_rate: f64,
        /// Motivo del incumplimiento.
        reason: String,
    },
}

impl SloVerdict {
    /// `true` si el veredicto es `Pass`.
    pub fn is_pass(&self) -> bool {
        matches!(self, Self::Pass { .. })
    }
}

impl SloGate {
    /// Evalúa duraciones (ms) y resultados (`true` = éxito, `false` = error).
    pub fn evaluate(&self, durations_ms: &[u64], outcomes: &[bool]) -> SloVerdict {
        let mut sorted = durations_ms.to_vec();
        sorted.sort_unstable();
        let p99_ms = if sorted.is_empty() {
            0
        } else {
            let index = ((sorted.len() as f64 * 0.99).ceil() as usize)
                .saturating_sub(1)
                .min(sorted.len() - 1);
            sorted[index]
        };
        let total = outcomes.len();
        let errors = outcomes.iter().filter(|ok| !**ok).count();
        let error_rate = if total == 0 {
            0.0
        } else {
            errors as f64 / total as f64
        };
        if p99_ms > self.max_p99_ms {
            return SloVerdict::Fail {
                p99_ms,
                error_rate,
                reason: format!("p99 {p99_ms}ms > {}ms", self.max_p99_ms),
            };
        }
        if error_rate > self.max_error_rate {
            return SloVerdict::Fail {
                p99_ms,
                error_rate,
                reason: format!("error_rate {error_rate:.4} > {:.4}", self.max_error_rate),
            };
        }
        SloVerdict::Pass { p99_ms, error_rate }
    }
}
