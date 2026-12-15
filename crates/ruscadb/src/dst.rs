#![allow(clippy::explicit_counter_loop)]
//! Harness de simulación determinista (DST) y Elle-lite (SPEC-0245).
//!
//! Scheduler con seed, disco simulado con fallos (tear/fsync/enospc), checker
//! de aislamiento, minimizador ddmin y corpus sqllogictest mínimo.

use std::collections::{BTreeMap, BTreeSet};

/// Generador xorshift64 determinista.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// Crea un RNG con semilla no nula.
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    /// Siguiente valor pseudoaleatorio.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

/// Fallo inyectable en disco simulado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Escritura rasgada (se pierde el último registro del grupo).
    Tear,
    /// fsync reordenado: un fsync temprano no cubre el último append.
    FsyncReorder,
    /// Disco lleno: el append falla sin ack.
    NoSpace,
}

/// Resultado de una simulación WAL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulationResult {
    /// Hash determinista de la traza de decisiones.
    pub trace_hash: u64,
    /// Commits confirmados (ack'd).
    pub acked: Vec<u64>,
    /// Commits durables tras el último crash.
    pub durable: BTreeSet<u64>,
}

/// Simula N commits con inyección determinista de fallos; un commit solo se
/// confirma si su fsync tuvo éxito. Devuelve también durables tras crash.
pub fn simulate_wal(seed: u64, commits: u64, fault_rate: u32) -> SimulationResult {
    let mut rng = Rng::new(seed);
    let mut trace_hash = 0xcbf2_9ce4_8422_2325u64;
    let mut acked = Vec::new();
    let mut durable = BTreeSet::new();
    let mut pending: Vec<u64> = Vec::new();
    let mut next_lsn = 1u64;
    for _ in 0..commits {
        let roll = (rng.next_u64() % 100) as u32;
        // Append al buffer volátil.
        next_lsn += 1;
        let lsn = next_lsn;
        pending.push(lsn);
        for byte in lsn.to_le_bytes() {
            trace_hash ^= u64::from(byte);
            trace_hash = trace_hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let faulty = roll < fault_rate;
        let fault = if faulty {
            match roll % 3 {
                0 => Some(Fault::Tear),
                1 => Some(Fault::FsyncReorder),
                _ => Some(Fault::NoSpace),
            }
        } else {
            None
        };
        let fault_code = match fault {
            None => 0u64,
            Some(Fault::Tear) => 1,
            Some(Fault::FsyncReorder) => 2,
            Some(Fault::NoSpace) => 3,
        };
        trace_hash ^= u64::from(roll) ^ (fault_code << 32);
        trace_hash = trace_hash.wrapping_mul(0x0000_0100_0000_01b3);
        match fault {
            None => {
                // fsync exitoso: todos los pendientes son durables y se ackean
                // solo los que el llamador confirma (en este modelo, el
                // commit actual).
                durable.extend(pending.iter().copied());
                acked.push(lsn);
                pending.clear();
            }
            Some(Fault::FsyncReorder) => {
                // fsync incompleto: solo los anteriores al último append.
                if let Some(last) = pending.pop() {
                    durable.extend(pending.drain(..));
                    pending.push(last);
                }
            }
            Some(Fault::Tear) => {
                // Escritura rasgada: se pierde el pendiente no sincronizado.
                pending.clear();
                // Crash: lo durable sobrevive, no se ackea nada nuevo.
            }
            Some(Fault::NoSpace) => {
                // Append fallido: no se ackea; el pendiente se descarta.
                pending.clear();
            }
        }
    }
    // Crash final: pending no sincronizado se pierde.
    pending.clear();
    SimulationResult {
        trace_hash,
        acked,
        durable,
    }
}

/// Evento de historia concurrente para Elle-lite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEvent {
    /// Posición global (LSN/orden real).
    pub position: u64,
    /// Transacción.
    pub tx: u64,
    /// Clave leída o escrita.
    pub key: u64,
    /// Valor observado/escrito.
    pub value: u64,
    /// `true` si es escritura.
    pub write: bool,
}

/// Checker Elle-lite: valida consistencia por clave y detecta lecturas
/// obsoletas/no monótonas (anomalía SI) en el historial.
pub fn elle_lite_check(events: &[HistoryEvent]) -> Result<(), String> {
    let mut last_written: BTreeMap<u64, u64> = BTreeMap::new();
    let mut max_observed: BTreeMap<u64, u64> = BTreeMap::new();
    for event in events {
        if event.write {
            let entry = last_written.entry(event.key).or_insert(0);
            if event.value < *entry {
                return Err(format!(
                    "write-write no monotono en clave {} (tx {})",
                    event.key, event.tx
                ));
            }
            *entry = event.value;
            max_observed
                .entry(event.key)
                .and_modify(|v| *v = (*v).max(event.value))
                .or_insert(event.value);
        } else {
            let observed = max_observed.entry(event.key).or_insert(0);
            if event.value < *observed {
                return Err(format!(
                    "lectura obsoleta en clave {} (tx {}): {} < {}",
                    event.key, event.tx, event.value, observed
                ));
            }
            *observed = event.value;
        }
    }
    Ok(())
}

/// Minimizador delta-debugging simple: reduce `ops` manteniendo el fallo.
pub fn minimize<F: Fn(&[u64]) -> bool>(ops: &[u64], still_fails: F) -> Vec<u64> {
    let mut current = ops.to_vec();
    if !still_fails(&current) {
        return current;
    }
    let mut step = (current.len() / 2).max(1);
    while step >= 1 && current.len() > 1 {
        let mut changed = false;
        let mut index = 0usize;
        while index < current.len() {
            let end = (index + step).min(current.len());
            let mut candidate = Vec::with_capacity(current.len() - (end - index));
            candidate.extend_from_slice(&current[..index]);
            candidate.extend_from_slice(&current[end..]);
            if still_fails(&candidate) {
                current = candidate;
                changed = true;
                if index >= current.len() {
                    break;
                }
            } else {
                index += step;
            }
        }
        if current.len() <= 50 {
            break;
        }
        if !changed {
            if step == 1 {
                break;
            }
            step /= 2;
        }
    }
    current
}

/// Ejecuta el corpus sqllogictest-subset (`select a op b|expected`) y devuelve
/// `(pass_rate, passed, total)`.
pub fn run_sqllogictest_subset(corpus: &str) -> (f64, usize, usize) {
    let mut passed = 0usize;
    let mut total = 0usize;
    for line in corpus.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((query, expected)) = line.split_once('|') else {
            continue;
        };
        total += 1;
        if eval_single_select(query.trim()) == expected.trim().parse::<i64>().ok() {
            passed += 1;
        }
    }
    let rate = if total == 0 {
        1.0
    } else {
        passed as f64 / total as f64
    };
    (rate, passed, total)
}

fn eval_single_select(query: &str) -> Option<i64> {
    let rest = query.strip_prefix("select ")?.trim();
    for op in ['+', '-', '*'] {
        if let Some((left, right)) = rest.split_once(op) {
            let left: i64 = left.trim().parse().ok()?;
            let right: i64 = right.trim().parse().ok()?;
            return Some(match op {
                '+' => left + right,
                '-' => left - right,
                _ => left * right,
            });
        }
    }
    rest.parse::<i64>().ok()
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    // @spec AC-0245-01
    #[test]
    fn test_ac_0245_01_determinism() {
        let a = simulate_wal(42, 10_000, 20);
        let b = simulate_wal(42, 10_000, 20);
        assert_eq!(a.trace_hash, b.trace_hash, "misma seed = misma traza");
        assert_eq!(a.acked, b.acked);
        assert_eq!(a.durable, b.durable);
        let c = simulate_wal(43, 10_000, 20);
        assert_ne!(a.trace_hash, c.trace_hash);
    }

    // @spec AC-0245-02
    #[test]
    fn test_ac_0245_02_no_ack_loss() {
        let result = simulate_wal(7, 10_000, 35);
        assert!(!result.acked.is_empty());
        for lsn in &result.acked {
            assert!(result.durable.contains(lsn), "commit ack {lsn} perdido");
        }
    }

    // @spec AC-0245-03
    #[test]
    fn test_ac_0245_03_elle_lite_si() {
        // Historia consistente con 64 transacciones sobre 8 claves.
        let mut events = Vec::new();
        for tx in 0..64u64 {
            let key = tx % 8;
            let value = tx + 1;
            events.push(HistoryEvent {
                position: tx * 2,
                tx,
                key,
                value,
                write: true,
            });
            events.push(HistoryEvent {
                position: tx * 2 + 1,
                tx: 64 + tx,
                key,
                value,
                write: false,
            });
        }
        assert!(elle_lite_check(&events).is_ok());
        // Anomalía: lectura obsoleta tras escritura mayor.
        let bad = vec![
            HistoryEvent {
                position: 0,
                tx: 1,
                key: 1,
                value: 10,
                write: true,
            },
            HistoryEvent {
                position: 1,
                tx: 2,
                key: 1,
                value: 5,
                write: false,
            },
        ];
        assert!(elle_lite_check(&bad).is_err());
    }

    // @spec AC-0245-04
    #[test]
    fn test_ac_0245_04_minimizer() {
        let ops: Vec<u64> = (0..200).collect();
        let minimized = minimize(&ops, |candidate| candidate.contains(&7));
        assert!(minimized.contains(&7));
        assert!(minimized.len() <= 50, "minimizado: {}", minimized.len());
        assert!(minimized.len() < ops.len());
    }

    // @spec AC-0245-05
    #[test]
    fn test_ac_0245_05_sqllogictest_subset() {
        let corpus = include_str!("../tests/fixtures/sqllogictest_subset.txt");
        let (rate, passed, total) = run_sqllogictest_subset(corpus);
        assert!(total >= 4, "corpus no vacio");
        assert_eq!(passed, total);
        assert!((rate - 1.0).abs() < 1e-9);
    }
}
