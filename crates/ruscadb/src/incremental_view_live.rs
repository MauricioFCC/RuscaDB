//! Vistas incrementales (DBSP-lite) y LIVE SELECT (SPEC-0244).
//!
//! Mantiene agregados materializados con deltas O(cambio), suscripciones con
//! filtro y backpressure, y persistencia del estado incremental.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::Path;

/// Vista agregada `clave -> (count, sum)` actualizada por deltas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaterializedAgg {
    groups: BTreeMap<i64, (i64, i64)>,
}

impl MaterializedAgg {
    /// Aplica un delta: altas `(k, v)` y bajas `(k, v)` (Z-set con signo).
    pub fn apply_delta(&mut self, added: &[(i64, i64)], removed: &[(i64, i64)]) {
        for (key, value) in added {
            let entry = self.groups.entry(*key).or_insert((0, 0));
            entry.0 += 1;
            entry.1 += *value;
        }
        for (key, value) in removed {
            if let Some(entry) = self.groups.get_mut(key) {
                entry.0 -= 1;
                entry.1 -= *value;
                if entry.0 <= 0 {
                    self.groups.remove(key);
                }
            }
        }
    }

    /// Estado `clave -> (count, sum)`.
    pub fn groups(&self) -> &BTreeMap<i64, (i64, i64)> {
        &self.groups
    }

    /// Oráculo no incremental: agrega todas las filas vivas.
    pub fn oracle(rows: &[(i64, i64)]) -> BTreeMap<i64, (i64, i64)> {
        let mut state = MaterializedAgg::default();
        state.apply_delta(rows, &[]);
        state.groups
    }

    /// Persiste el estado incremental de forma atómica.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut text = String::from("IVM1\n");
        for (key, (count, sum)) in &self.groups {
            text.push_str(&format!("{key} {count} {sum}\n"));
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, text).map_err(|e| format!("ivm save: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("ivm rename: {e}"))
    }

    /// Carga el estado incremental persistido.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("ivm load: {e}"))?;
        if !text.starts_with("IVM1\n") {
            return Err("ivm: cabecera invalida".to_string());
        }
        let mut state = Self::default();
        for line in text.lines().skip(1) {
            let mut parts = line.split_whitespace();
            let (Some(key), Some(count), Some(sum)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if let (Ok(key), Ok(count), Ok(sum)) =
                (key.parse::<i64>(), count.parse::<i64>(), sum.parse::<i64>())
            {
                state.groups.insert(key, (count, sum));
            }
        }
        Ok(state)
    }
}

/// Suscripción LIVE SELECT con filtro, cola acotada y orden por LSN.
#[derive(Debug)]
pub struct LiveSelect {
    predicate: fn(i64) -> bool,
    capacity: usize,
    queue: VecDeque<(u64, i64)>,
    dropped: u64,
}

impl LiveSelect {
    /// Crea una suscripción con un filtro sobre la clave de fila.
    pub fn new(predicate: fn(i64) -> bool, capacity: usize) -> Self {
        Self {
            predicate,
            capacity: capacity.max(1),
            queue: VecDeque::new(),
            dropped: 0,
        }
    }

    /// Notifica un cambio `(lsn, key)`; no bloquea y aplica backpressure.
    pub fn notify(&mut self, lsn: u64, key: i64) -> Result<(), String> {
        if !(self.predicate)(key) {
            return Ok(());
        }
        if self.queue.len() >= self.capacity {
            self.dropped += 1;
            return Err("live select: backpressure".to_string());
        }
        self.queue.push_back((lsn, key));
        Ok(())
    }

    /// Siguiente evento ordenado por llegada (LSN monótono).
    pub fn poll(&mut self) -> Option<(u64, i64)> {
        self.queue.pop_front()
    }

    /// Eventos descartados por backpressure.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    // @spec AC-0244-01
    #[test]
    fn test_ac_0244_01_materialized_view_incremental_equivalence() {
        let mut view = MaterializedAgg::default();
        let mut rows: Vec<(i64, i64)> = Vec::new();
        for i in 0..50i64 {
            let row = (i % 5, i * 3);
            rows.push(row);
            view.apply_delta(&[row], &[]);
            assert_eq!(view.groups(), &MaterializedAgg::oracle(&rows));
        }
        // updates y deletes
        let removed = rows.remove(10);
        view.apply_delta(&[], &[removed]);
        assert_eq!(view.groups(), &MaterializedAgg::oracle(&rows));
        let added = (2, 999);
        rows.push(added);
        view.apply_delta(&[added], &[]);
        assert_eq!(view.groups(), &MaterializedAgg::oracle(&rows));
    }

    // @spec AC-0244-02
    #[test]
    fn test_ac_0244_02_live_select_filtered_ordered() {
        let mut live = LiveSelect::new(|key| key >= 10, 2);
        assert!(live.notify(1, 5).is_ok(), "irrelevante no encola");
        assert!(live.notify(2, 10).is_ok());
        assert!(live.notify(3, 11).is_ok());
        assert!(live.notify(4, 12).is_err(), "backpressure");
        assert_eq!(live.dropped(), 1);
        assert_eq!(live.poll(), Some((2, 10)));
        assert_eq!(live.poll(), Some((3, 11)));
        assert_eq!(live.poll(), None);
    }

    // @spec AC-0244-03
    #[test]
    fn test_ac_0244_03_crash_recovers_incremental_state() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("ivm.state");
        let mut view = MaterializedAgg::default();
        view.apply_delta(&[(1, 10), (1, 20), (2, 5)], &[]);
        view.save(&path).expect("save");
        let mut loaded = MaterializedAgg::load(&path).expect("load");
        let mut rows = vec![(1, 10), (1, 20), (2, 5)];
        assert_eq!(loaded.groups(), &MaterializedAgg::oracle(&rows));
        rows.push((2, 7));
        loaded.apply_delta(&[(2, 7)], &[]);
        assert_eq!(loaded.groups(), &MaterializedAgg::oracle(&rows));
    }
}
