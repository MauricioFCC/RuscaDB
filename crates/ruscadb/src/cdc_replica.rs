//! CDC y réplica embebida basada en WAL (SPEC-0243).
//!
//! Stream de operaciones ordenado por LSN con reanudación por checkpoint,
//! réplica idempotente y cola acotada que no bloquea al writer.

use std::collections::{BTreeMap, VecDeque};

/// Operación lógica de CDC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// Upsert `(tabla, clave) -> valor`.
    Put {
        /// Tabla destino.
        table: String,
        /// Clave de fila.
        key: i64,
        /// Valor serializado.
        value: String,
    },
    /// Borrado de `(tabla, clave)`.
    Delete {
        /// Tabla destino.
        table: String,
        /// Clave de fila.
        key: i64,
    },
}

/// Frame CDC con LSN monótono.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdcFrame {
    /// Posición en el WAL lógico.
    pub lsn: u64,
    /// Operación capturada.
    pub op: Op,
}

/// Log CDC en memoria con filtro por tabla.
#[derive(Debug, Default)]
pub struct CdcLog {
    frames: Vec<CdcFrame>,
}

impl CdcLog {
    /// Registra un frame (LSN debe ser creciente).
    pub fn append(&mut self, lsn: u64, op: Op) {
        self.frames.push(CdcFrame { lsn, op });
    }

    /// Stream reanudable desde `from_lsn` (exclusivo) con filtro opcional.
    pub fn stream(&self, from_lsn: u64, table: Option<&str>) -> Vec<CdcFrame> {
        self.frames
            .iter()
            .filter(|frame| frame.lsn > from_lsn)
            .filter(|frame| match (table, &frame.op) {
                (None, _) => true,
                (Some(wanted), Op::Put { table, .. }) => table == wanted,
                (Some(wanted), Op::Delete { table, .. }) => table == wanted,
            })
            .cloned()
            .collect()
    }
}

/// Estado de un consumidor CDC (su último LSN aplicado).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConsumerCheckpoint {
    /// Último LSN procesado.
    pub last_lsn: u64,
}

/// Réplica embebida que aplica frames de forma idempotente por LSN.
#[derive(Debug, Default)]
pub struct Replica {
    state: BTreeMap<(String, i64), String>,
    checkpoint: ConsumerCheckpoint,
}

impl Replica {
    /// Aplica un frame; si `lsn <= last_lsn` es no-op (idempotente).
    pub fn apply(&mut self, frame: &CdcFrame) {
        if frame.lsn <= self.checkpoint.last_lsn {
            return;
        }
        match &frame.op {
            Op::Put { table, key, value } => {
                self.state.insert((table.clone(), *key), value.clone());
            }
            Op::Delete { table, key } => {
                self.state.remove(&(table.clone(), *key));
            }
        }
        self.checkpoint.last_lsn = frame.lsn;
    }

    /// Aplica un lote completo.
    pub fn apply_batch(&mut self, frames: &[CdcFrame]) {
        for frame in frames {
            self.apply(frame);
        }
    }

    /// Último LSN aplicado.
    pub fn last_lsn(&self) -> u64 {
        self.checkpoint.last_lsn
    }

    /// Valor replicado de una fila.
    pub fn get(&self, table: &str, key: i64) -> Option<&str> {
        self.state
            .get(&(table.to_string(), key))
            .map(String::as_str)
    }

    /// Número de filas vivas en la réplica.
    pub fn len(&self) -> usize {
        self.state.len()
    }

    /// `true` si la réplica está vacía.
    pub fn is_empty(&self) -> bool {
        self.state.is_empty()
    }
}

/// Cola acotada por consumidor para evitar que un lector lento bloquee al
/// writer. `push` devuelve error de backpressure en vez de esperar.
#[derive(Debug)]
pub struct BoundedCdcQueue {
    capacity: usize,
    queue: VecDeque<CdcFrame>,
    dropped: u64,
}

impl BoundedCdcQueue {
    /// Crea una cola con capacidad máxima.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            queue: VecDeque::new(),
            dropped: 0,
        }
    }

    /// Encola sin bloquear; error tipado si está llena.
    pub fn push(&mut self, frame: CdcFrame) -> Result<(), String> {
        if self.queue.len() >= self.capacity {
            self.dropped += 1;
            return Err("cdc: backpressure (consumidor lento)".to_string());
        }
        self.queue.push_back(frame);
        Ok(())
    }

    /// Extrae el siguiente frame.
    pub fn pop(&mut self) -> Option<CdcFrame> {
        self.queue.pop_front()
    }

    /// Frames descartados por backpressure.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    fn put(lsn: u64, table: &str, key: i64, value: &str) -> CdcFrame {
        CdcFrame {
            lsn,
            op: Op::Put {
                table: table.to_string(),
                key,
                value: value.to_string(),
            },
        }
    }

    // @spec AC-0243-01
    #[test]
    fn test_ac_0243_01_cdc_stream_ordered_resume() {
        let mut log = CdcLog::default();
        log.append(1, put(1, "t", 1, "a").op);
        log.append(2, put(2, "t", 2, "b").op);
        log.append(3, put(3, "otra", 1, "x").op);
        log.append(
            4,
            Op::Delete {
                table: "t".to_string(),
                key: 1,
            },
        );
        let all = log.stream(0, Some("t"));
        assert_eq!(all.iter().map(|f| f.lsn).collect::<Vec<_>>(), vec![1, 2, 4]);
        let resumed = log.stream(all[1].lsn, Some("t"));
        assert_eq!(resumed.iter().map(|f| f.lsn).collect::<Vec<_>>(), vec![4]);
    }

    // @spec AC-0243-02
    #[test]
    fn test_ac_0243_02_replica_apply_idempotent() {
        let frames = vec![
            put(1, "t", 1, "v1"),
            put(2, "t", 2, "v2"),
            CdcFrame {
                lsn: 3,
                op: Op::Put {
                    table: "t".to_string(),
                    key: 1,
                    value: "v1b".to_string(),
                },
            },
            CdcFrame {
                lsn: 4,
                op: Op::Delete {
                    table: "t".to_string(),
                    key: 2,
                },
            },
        ];
        let mut replica = Replica::default();
        replica.apply_batch(&frames);
        assert_eq!(replica.get("t", 1), Some("v1b"));
        assert_eq!(replica.get("t", 2), None);
        assert_eq!(replica.len(), 1);
        assert_eq!(replica.last_lsn(), 4);
        let snapshot = (replica.len(), replica.last_lsn());
        replica.apply_batch(&frames);
        assert_eq!(
            (replica.len(), replica.last_lsn()),
            snapshot,
            "reaplicar es idempotente"
        );
    }

    // @spec AC-0243-03
    #[test]
    fn test_ac_0243_03_slow_consumer_does_not_block_writer() {
        let mut queue = BoundedCdcQueue::new(2);
        queue.push(put(1, "t", 1, "a")).expect("1");
        queue.push(put(2, "t", 2, "b")).expect("2");
        let err = queue.push(put(3, "t", 3, "c")).expect_err("backpressure");
        assert!(err.contains("backpressure"));
        assert_eq!(queue.dropped(), 1);
        assert_eq!(queue.pop().map(|f| f.lsn), Some(1));
        assert!(queue.push(put(4, "t", 4, "d")).is_ok());
    }
}
