//! Agregados OHLCV continuos persistidos (SPEC-0260).
//!
//! Las definiciones y buckets viven en memoria en `Database` y se persisten de
//! forma versionada en el sidecar `<data>.ts_ohlcv.json`. Cada punto actualiza
//! solo su bucket (`O(log B)`), la retencion/downsampling es opt-in (por
//! defecto no se borra nada) y puede configurarse desde `RetentionPolicy`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use ruscadb_core::{RuscaError, ScalarValue};
use serde::{Deserialize, Serialize};

use crate::database::Database;

/// Version del esquema del sidecar `<data>.ts_ohlcv.json`.
pub const TS_OHLCV_SCHEMA_VERSION: u32 = 1;

/// Punto OHLCV de entrada (barra NT8/MT5 o trade agregado).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OhlcvPoint {
    /// Timestamp en milisegundos.
    pub ts_ms: i64,
    /// Precio de apertura.
    pub open: f64,
    /// Precio maximo.
    pub high: f64,
    /// Precio minimo.
    pub low: f64,
    /// Precio de cierre.
    pub close: f64,
    /// Volumen del periodo.
    pub volume: f64,
}

impl OhlcvPoint {
    /// Valida que el punto sea finito, con `high >= low` y volumen no negativo.
    ///
    /// Returns:
    ///     `Ok(())` si el punto es valido.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] con el motivo accionable.
    pub fn validate(&self) -> Result<(), RuscaError> {
        let finite = [self.open, self.high, self.low, self.close, self.volume]
            .iter()
            .all(|value| value.is_finite());
        if !finite {
            return Err(RuscaError::InvalidConfig(
                "punto OHLCV con precio/volumen no finito".to_string(),
            ));
        }
        if self.high < self.low {
            return Err(RuscaError::InvalidConfig(format!(
                "punto OHLCV invalido: high {} < low {}",
                self.high, self.low
            )));
        }
        if self.volume < 0.0 {
            return Err(RuscaError::InvalidConfig(format!(
                "punto OHLCV invalido: volume {} < 0",
                self.volume
            )));
        }
        Ok(())
    }
}

/// Bucket OHLCV agregado.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OhlcvBucket {
    /// Primer precio de la ventana (por timestamp).
    pub open: f64,
    /// Precio maximo de la ventana.
    pub high: f64,
    /// Precio minimo de la ventana.
    pub low: f64,
    /// Ultimo precio de la ventana (por timestamp).
    pub close: f64,
    /// Volumen acumulado.
    pub volume: f64,
    /// Numero de puntos de entrada agregados.
    pub count: u64,
}

/// Estado interno con los timestamps de apertura/cierre para ordenar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct StoredBucket {
    bucket: OhlcvBucket,
    open_ts: i64,
    close_ts: i64,
}

/// Politica de retencion/downsampling de un agregado OHLCV.
///
/// Por defecto (`Default`) no elimina ni comprime ningun bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OhlcvRetention {
    /// TTL en milisegundos: buckets con `start < now - ttl` son "vencidos".
    pub ttl_ms: Option<i64>,
    /// Tamano de ventana para resumir buckets antiguos (`<= 1` = sin resumen).
    pub downsample_window: usize,
    /// Umbral en milisegundos: buckets con `start < now - umbral` se resumen.
    pub downsample_threshold_ms: Option<i64>,
}

impl OhlcvRetention {
    /// Crea una politica sin retencion (default: no borra nada).
    ///
    /// Returns:
    ///     Politica no-op.
    pub fn none() -> Self {
        Self::default()
    }

    /// Crea una politica con TTL y sin downsampling.
    ///
    /// Args:
    ///     ttl_ms: Antiguedad maxima en milisegundos.
    ///
    /// Returns:
    ///     Politica configurada.
    pub fn ttl(ttl_ms: i64) -> Self {
        Self {
            ttl_ms: (ttl_ms > 0).then_some(ttl_ms),
            ..Self::default()
        }
    }

    /// Configura downsampling de buckets antiguos.
    ///
    /// Args:
    ///     window: Buckets agrupados por resumen.
    ///     threshold_ms: Antiguedad a partir de la cual se resume.
    ///
    /// Returns:
    ///     Politica actualizada.
    pub fn with_downsample(mut self, window: usize, threshold_ms: i64) -> Self {
        self.downsample_window = window;
        self.downsample_threshold_ms = (window > 1).then_some(threshold_ms);
        self
    }

    /// Construye la politica desde [`crate::ts_retention::RetentionPolicy`].
    ///
    /// Args:
    ///     policy: Politica de retencion de time-series existente.
    ///
    /// Returns:
    ///     Politica OHLCV equivalente.
    #[cfg(feature = "ts-retention")]
    pub fn from_policy(policy: &crate::ts_retention::RetentionPolicy) -> Self {
        Self {
            ttl_ms: (policy.ttl_ms > 0).then_some(policy.ttl_ms),
            downsample_window: policy.downsample_window,
            downsample_threshold_ms: (policy.downsample_window > 1)
                .then_some(policy.downsample_threshold_ms),
        }
    }
}

/// Resultado de aplicar retencion/downsampling a un agregado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OhlcvCompactionReport {
    /// Buckets vencidos por TTL observados.
    pub expired: usize,
    /// Buckets de detalle eliminados al resumir.
    pub compacted: usize,
    /// Buckets restantes tras la compactacion.
    pub remaining: usize,
}

/// Agregado OHLCV continuo por ventana temporal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OhlcvAggregate {
    /// Nombre logico unico del agregado.
    pub name: String,
    /// Tamano de ventana en milisegundos (`<= 0` = un bucket por timestamp).
    pub window_ms: i64,
    /// Politica de retencion/downsampling (default no-op).
    pub retention: OhlcvRetention,
    buckets: BTreeMap<i64, StoredBucket>,
}

impl OhlcvAggregate {
    /// Crea un agregado vacio.
    ///
    /// Args:
    ///     name: Nombre logico.
    ///     window_ms: Ventana en milisegundos.
    ///     retention: Politica de retencion/downsampling.
    ///
    /// Returns:
    ///     Agregado sin buckets.
    pub fn new(name: impl Into<String>, window_ms: i64, retention: OhlcvRetention) -> Self {
        Self {
            name: name.into(),
            window_ms,
            retention,
            buckets: BTreeMap::new(),
        }
    }

    /// Inicio del bucket al que pertenece `ts_ms`.
    ///
    /// Args:
    ///     ts_ms: Timestamp en milisegundos.
    ///
    /// Returns:
    ///     Inicio alineado con `div_euclid` (`ts_ms` si `window_ms <= 0`).
    pub fn bucket_start(&self, ts_ms: i64) -> i64 {
        if self.window_ms <= 0 {
            ts_ms
        } else {
            ts_ms.div_euclid(self.window_ms) * self.window_ms
        }
    }

    /// Anade un punto OHLCV y actualiza solo su bucket (`O(log B)`).
    ///
    /// Args:
    ///     point: Punto OHLCV validado.
    ///
    /// Returns:
    ///     Inicio del bucket actualizado.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el punto es invalido.
    pub fn add_point(&mut self, point: &OhlcvPoint) -> Result<i64, RuscaError> {
        point.validate()?;
        let start = self.bucket_start(point.ts_ms);
        if let Some(stored) = self.buckets.get_mut(&start) {
            if point.ts_ms < stored.open_ts {
                stored.open_ts = point.ts_ms;
                stored.bucket.open = point.open;
            }
            if point.ts_ms >= stored.close_ts {
                stored.close_ts = point.ts_ms;
                stored.bucket.close = point.close;
            }
            stored.bucket.high = stored.bucket.high.max(point.high);
            stored.bucket.low = stored.bucket.low.min(point.low);
            stored.bucket.volume += point.volume;
            stored.bucket.count += 1;
        } else {
            self.buckets.insert(
                start,
                StoredBucket {
                    bucket: OhlcvBucket {
                        open: point.open,
                        high: point.high,
                        low: point.low,
                        close: point.close,
                        volume: point.volume,
                        count: 1,
                    },
                    open_ts: point.ts_ms,
                    close_ts: point.ts_ms,
                },
            );
        }
        Ok(start)
    }

    /// Instantanea ordenada `(inicio, bucket)`.
    ///
    /// Returns:
    ///     Buckets por timestamp ascendente.
    pub fn snapshot(&self) -> Vec<(i64, OhlcvBucket)> {
        self.buckets
            .iter()
            .map(|(&start, stored)| (start, stored.bucket))
            .collect()
    }

    /// Numero de buckets.
    ///
    /// Returns:
    ///     Cardinalidad de buckets.
    pub fn bucket_count(&self) -> usize {
        self.buckets.len()
    }

    /// Numero de puntos agregados.
    ///
    /// Returns:
    ///     Suma de `count`.
    pub fn point_count(&self) -> u64 {
        self.buckets
            .values()
            .map(|stored| stored.bucket.count)
            .sum()
    }

    /// Calcula los buckets en lote desde cero (oraculo de `add_point`).
    ///
    /// Args:
    ///     window_ms: Ventana en milisegundos.
    ///     points: Puntos OHLCV.
    ///
    /// Returns:
    ///     Buckets `(inicio, OhlcvBucket)` ordenados.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si un punto es invalido.
    pub fn compute_batch(
        window_ms: i64,
        points: &[OhlcvPoint],
    ) -> Result<Vec<(i64, OhlcvBucket)>, RuscaError> {
        let mut aggregate = Self::new("batch", window_ms, OhlcvRetention::none());
        for point in points {
            aggregate.add_point(point)?;
        }
        Ok(aggregate.snapshot())
    }

    /// Aplica retencion/downsampling con un reloj `now_ms` explicito.
    ///
    /// Los buckets vencidos por TTL se eliminan si `downsample_window <= 1`;
    /// con `downsample_window > 1` se sustituyen por resumenes OHLCV. Los
    /// buckets antiguos (bajo `downsample_threshold_ms`) tambien se resumen y
    /// los recientes quedan intactos.
    ///
    /// Args:
    ///     now_ms: Reloj de referencia en milisegundos.
    ///
    /// Returns:
    ///     [`OhlcvCompactionReport`] con vencidos, comprimidos y restantes.
    pub fn compact(&mut self, now_ms: i64) -> OhlcvCompactionReport {
        let window = self.retention.downsample_window.max(1);
        let cutoff_ttl = self.retention.ttl_ms.map(|ttl| now_ms.saturating_sub(ttl));
        let cutoff_down = self
            .retention
            .downsample_threshold_ms
            .filter(|_| window > 1)
            .map(|threshold| now_ms.saturating_sub(threshold));
        let old = std::mem::take(&mut self.buckets);
        let mut report = OhlcvCompactionReport::default();
        let mut keep: Vec<(i64, StoredBucket)> = Vec::new();
        let mut candidates: Vec<(i64, StoredBucket)> = Vec::new();
        for (start, stored) in old {
            let expired = cutoff_ttl.is_some_and(|cutoff| start < cutoff);
            let old_bucket = cutoff_down.is_some_and(|cutoff| start < cutoff);
            if expired {
                report.expired += 1;
                if window <= 1 {
                    continue;
                }
                candidates.push((start, stored));
            } else if old_bucket {
                candidates.push((start, stored));
            } else {
                keep.push((start, stored));
            }
        }
        for (start, stored) in keep {
            self.buckets.insert(start, stored);
        }
        for chunk in candidates.chunks(window) {
            let first = chunk[0];
            let mut summary = first.1;
            for (_, stored) in &chunk[1..] {
                summary.bucket.high = summary.bucket.high.max(stored.bucket.high);
                summary.bucket.low = summary.bucket.low.min(stored.bucket.low);
                summary.bucket.close = stored.bucket.close;
                summary.bucket.volume += stored.bucket.volume;
                summary.bucket.count += stored.bucket.count;
                summary.close_ts = stored.close_ts;
            }
            report.compacted += chunk.len() - 1;
            self.buckets.insert(first.0, summary);
        }
        report.remaining = self.buckets.len();
        report
    }
}

/// Estado persistido del sidecar de agregados OHLCV.
#[derive(Debug, Serialize, Deserialize)]
struct TsOhlcvFile {
    version: u32,
    aggregates: Vec<OhlcvAggregate>,
}

/// Convierte un escalar relacional en `f64` (si es numerico).
fn scalar_as_f64(value: Option<&ScalarValue>) -> Option<f64> {
    match value? {
        ScalarValue::Float(inner) => Some(*inner),
        ScalarValue::Int(inner) => Some(*inner as f64),
        ScalarValue::UInt(inner) => Some(*inner as f64),
        _ => None,
    }
}

/// Convierte un escalar relacional en timestamp en milisegundos.
fn scalar_as_ms(value: Option<&ScalarValue>) -> Option<i64> {
    match value? {
        ScalarValue::Int(inner) => Some(*inner),
        ScalarValue::UInt(inner) => i64::try_from(*inner).ok(),
        ScalarValue::TimestampMillis(inner) => Some(*inner),
        _ => None,
    }
}

impl Database {
    /// Ruta del sidecar `<data>.ts_ohlcv.json`.
    ///
    /// Returns:
    ///     Ruta derivada del `data_path` de la base.
    fn ts_ohlcv_path(&self) -> PathBuf {
        self.sidecar_path("ts_ohlcv.json")
    }

    /// Restaura los agregados OHLCV persistidos al abrir la base (best-effort).
    pub(crate) fn restore_ts_aggregates(&mut self) {
        let path = self.ts_ohlcv_path();
        let Ok(text) = fs::read_to_string(&path) else {
            return;
        };
        let Ok(file) = serde_json::from_str::<TsOhlcvFile>(&text) else {
            return;
        };
        if file.version != TS_OHLCV_SCHEMA_VERSION {
            return;
        }
        self.ts_aggregates = file
            .aggregates
            .into_iter()
            .map(|aggregate| (aggregate.name.clone(), aggregate))
            .collect();
    }

    /// Persiste de forma atomica los agregados OHLCV en el sidecar versionado.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si falla la serializacion;
    ///     [`RuscaError::Io`] si falla la escritura/renombrado.
    fn persist_ts_aggregates(&self) -> Result<(), RuscaError> {
        let path = self.ts_ohlcv_path();
        let file = TsOhlcvFile {
            version: TS_OHLCV_SCHEMA_VERSION,
            aggregates: self.ts_aggregates.values().cloned().collect(),
        };
        let bytes = serde_json::to_vec_pretty(&file)
            .map_err(|error| RuscaError::InvalidConfig(format!("ts ohlcv serialize: {error}")))?;
        let tmp = path.with_extension("ts_ohlcv.json.tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Crea una definicion de agregado OHLCV continuo persistido.
    ///
    /// Args:
    ///     name: Nombre unico del agregado.
    ///     window_ms: Ventana del bucket en milisegundos.
    ///     retention: Politica de retencion/downsampling (default no-op).
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el nombre esta vacio o ya existe;
    ///     [`RuscaError::Io`] si falla la persistencia.
    pub fn create_ohlcv_aggregate(
        &mut self,
        name: &str,
        window_ms: i64,
        retention: OhlcvRetention,
    ) -> Result<(), RuscaError> {
        if name.trim().is_empty() {
            return Err(RuscaError::InvalidConfig(
                "el nombre del agregado OHLCV no puede estar vacio".to_string(),
            ));
        }
        if self.ts_aggregates.contains_key(name) {
            return Err(RuscaError::InvalidConfig(format!(
                "el agregado OHLCV '{name}' ya existe"
            )));
        }
        self.ts_aggregates.insert(
            name.to_string(),
            OhlcvAggregate::new(name, window_ms, retention),
        );
        self.persist_ts_aggregates()
    }

    /// Crea una definicion OHLCV usando una [`crate::ts_retention::RetentionPolicy`].
    ///
    /// Args:
    ///     name: Nombre unico del agregado.
    ///     window_ms: Ventana del bucket en milisegundos.
    ///     policy: Politica de retencion existente.
    ///
    /// Errors:
    ///     Las de [`Self::create_ohlcv_aggregate`].
    #[cfg(feature = "ts-retention")]
    pub fn create_ohlcv_aggregate_from_policy(
        &mut self,
        name: &str,
        window_ms: i64,
        policy: &crate::ts_retention::RetentionPolicy,
    ) -> Result<(), RuscaError> {
        self.create_ohlcv_aggregate(name, window_ms, OhlcvRetention::from_policy(policy))
    }

    /// Elimina una definicion de agregado OHLCV.
    ///
    /// Args:
    ///     name: Nombre del agregado.
    ///
    /// Returns:
    ///     `true` si existia y se elimino.
    ///
    /// Errors:
    ///     [`RuscaError::Io`] si falla la persistencia.
    pub fn drop_ohlcv_aggregate(&mut self, name: &str) -> Result<bool, RuscaError> {
        let removed = self.ts_aggregates.remove(name).is_some();
        if removed {
            self.persist_ts_aggregates()?;
        }
        Ok(removed)
    }

    /// Consulta una definicion y sus buckets persistidos.
    ///
    /// Args:
    ///     name: Nombre del agregado.
    ///
    /// Returns:
    ///     Copia del agregado con su estado actual.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el agregado no existe.
    pub fn ohlcv_aggregate(&self, name: &str) -> Result<OhlcvAggregate, RuscaError> {
        self.ts_aggregates
            .get(name)
            .cloned()
            .ok_or_else(|| RuscaError::InvalidConfig(format!("agregado OHLCV '{name}' no existe")))
    }

    /// Lista los nombres de agregados OHLCV definidos (orden determinista).
    ///
    /// Returns:
    ///     Nombres ordenados alfabeticamente.
    pub fn ohlcv_aggregates(&self) -> Vec<String> {
        self.ts_aggregates.keys().cloned().collect()
    }

    /// Ingresa un punto OHLCV en un agregado (actualizacion incremental O(log B)).
    ///
    /// Args:
    ///     name: Agregado destino.
    ///     point: Punto OHLCV.
    ///
    /// Returns:
    ///     Inicio del bucket actualizado.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el agregado no existe o el punto
    ///     es invalido; [`RuscaError::Io`] si falla la persistencia.
    pub fn ingest_ohlcv(&mut self, name: &str, point: OhlcvPoint) -> Result<i64, RuscaError> {
        let aggregate = self.ts_aggregates.get_mut(name).ok_or_else(|| {
            RuscaError::InvalidConfig(format!("agregado OHLCV '{name}' no existe"))
        })?;
        let start = aggregate.add_point(&point)?;
        self.persist_ts_aggregates()?;
        Ok(start)
    }

    /// Ingresa un lote de puntos OHLCV validando todo antes de mutar.
    ///
    /// Args:
    ///     name: Agregado destino.
    ///     points: Puntos a ingresar en orden.
    ///
    /// Returns:
    ///     Numero de puntos ingresados.
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el agregado no existe o algun
    ///     punto es invalido (sin mutar); [`RuscaError::Io`] al persistir.
    pub fn ingest_ohlcv_points(
        &mut self,
        name: &str,
        points: &[OhlcvPoint],
    ) -> Result<usize, RuscaError> {
        for point in points {
            point.validate()?;
        }
        let aggregate = self.ts_aggregates.get_mut(name).ok_or_else(|| {
            RuscaError::InvalidConfig(format!("agregado OHLCV '{name}' no existe"))
        })?;
        for point in points {
            aggregate.add_point(point)?;
        }
        self.persist_ts_aggregates()?;
        Ok(points.len())
    }

    /// Ingresa las filas de una tabla (`ts`, `open`, `high`, `low`, `close`,
    /// `volume`) en un agregado OHLCV.
    ///
    /// Args:
    ///     name: Agregado destino.
    ///     table: Tabla relacional con las columnas OHLCV.
    ///
    /// Returns:
    ///     Numero de filas ingresadas.
    ///
    /// Errors:
    ///     Las de `execute`/`ingest_ohlcv_points`; `InvalidConfig` si falta
    ///     una columna o tiene un tipo incompatible.
    pub fn ingest_ohlcv_from_table(
        &mut self,
        name: &str,
        table: &str,
    ) -> Result<usize, RuscaError> {
        let rows = self.execute(&format!("SELECT * FROM {table}"))?;
        let mut points = Vec::with_capacity(rows.len());
        for (index, row) in rows.iter().enumerate() {
            let ts_ms = scalar_as_ms(row.get("ts")).ok_or_else(|| {
                RuscaError::InvalidConfig(format!(
                    "fila {index} de '{table}': columna 'ts' ausente o no numerica"
                ))
            })?;
            let field = |column: &str| {
                scalar_as_f64(row.get(column)).ok_or_else(|| {
                    RuscaError::InvalidConfig(format!(
                        "fila {index} de '{table}': columna '{column}' ausente o no numerica"
                    ))
                })
            };
            let point = OhlcvPoint {
                ts_ms,
                open: field("open")?,
                high: field("high")?,
                low: field("low")?,
                close: field("close")?,
                volume: field("volume")?,
            };
            point.validate()?;
            points.push(point);
        }
        self.ingest_ohlcv_points(name, &points)
    }

    /// Aplica retencion/downsampling con un reloj `now_ms` explicito y persiste.
    ///
    /// Args:
    ///     name: Agregado destino.
    ///     now_ms: Reloj de referencia en milisegundos.
    ///
    /// Returns:
    ///     [`OhlcvCompactionReport`].
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si el agregado no existe;
    ///     [`RuscaError::Io`] si falla la persistencia.
    pub fn compact_ohlcv(
        &mut self,
        name: &str,
        now_ms: i64,
    ) -> Result<OhlcvCompactionReport, RuscaError> {
        let aggregate = self.ts_aggregates.get_mut(name).ok_or_else(|| {
            RuscaError::InvalidConfig(format!("agregado OHLCV '{name}' no existe"))
        })?;
        let report = aggregate.compact(now_ms);
        self.persist_ts_aggregates()?;
        Ok(report)
    }
}
