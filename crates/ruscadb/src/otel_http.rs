//! Exportador OTLP/HTTP mínimo (SPEC-0220).
//!
//! Envía el payload OTLP/JSON con `POST` sobre HTTP/1.1. Solo `http://`
//! (plaintext) para tests/edge; `https://` falla cerrado hasta inyectar un
//! adapter TLS.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use ruscadb_core::RuscaError;

use crate::otel::Span;
use crate::otel_real::OtelRealExporter;

/// Exportador OTLP/HTTP.
#[derive(Debug, Clone)]
pub struct OtlpHttpExporter {
    /// Endpoint `http://host:port/ruta`.
    endpoint: String,
    /// Timeout de conexión/lectura.
    timeout: Duration,
}

impl OtlpHttpExporter {
    /// Crea el exportador.
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            timeout: Duration::from_secs(2),
        }
    }

    /// Ajusta el timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Exporta spans y devuelve el tamaño del payload.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el endpoint no es `http://` o el
    ///     servidor responde distinto de 2xx.
    pub fn export(&self, service: &str, spans: &[Span]) -> Result<usize, RuscaError> {
        let body = OtelRealExporter::new().export_otlp(service, spans);
        let (host, port, path) = parse_http_endpoint(&self.endpoint)?;
        let mut stream = TcpStream::connect((host.as_str(), port)).map_err(RuscaError::Io)?;
        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(RuscaError::Io)?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(RuscaError::Io)?;
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(request.as_bytes())
            .map_err(RuscaError::Io)?;
        let mut response = String::new();
        stream
            .read_to_string(&mut response)
            .map_err(RuscaError::Io)?;
        let status = response
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| {
                RuscaError::InvalidConfig("OTLP: respuesta HTTP inválida".to_string())
            })?;
        if !(200..300).contains(&status) {
            return Err(RuscaError::InvalidConfig(format!(
                "OTLP: HTTP {status} al exportar spans"
            )));
        }
        Ok(body.len())
    }
}

/// Parsea `http://host:port/path`.
fn parse_http_endpoint(endpoint: &str) -> Result<(String, u16, String), RuscaError> {
    let rest = endpoint.strip_prefix("http://").ok_or_else(|| {
        RuscaError::InvalidConfig(
            "OTLP: solo http:// está habilitado; https requiere adapter TLS".to_string(),
        )
    })?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = authority.rsplit_once(':').ok_or_else(|| {
        RuscaError::InvalidConfig("OTLP: endpoint sin puerto (host:port)".to_string())
    })?;
    let port = port
        .parse::<u16>()
        .map_err(|_| RuscaError::InvalidConfig("OTLP: puerto inválido".to_string()))?;
    Ok((host.to_string(), port, format!("/{path}")))
}
