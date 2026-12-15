#![allow(clippy::type_complexity, clippy::collapsible_if)]
//! Fachada de writers concurrentes intra-proceso (SPEC-0231).
//!
//! MVCC en memoria con write-set por transacción, first-committer-wins y
//! journal durable de commits confirmados para recuperación acked-only.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Conflicto write-write retryable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteConflict {
    /// Clave en conflicto (`tabla:clave`).
    pub key: String,
}

impl fmt::Display for WriteConflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "conflicto write-write en '{}' (reintenta)", self.key)
    }
}

impl std::error::Error for WriteConflict {}

/// Transacción concurrente con snapshot MVCC y write-set propio.
#[derive(Debug)]
pub struct ConcurrentTxn {
    /// Número de commit visible al abrir la transacción.
    pub snapshot_seq: u64,
    writes: Vec<((String, i64), Option<String>)>,
}

impl ConcurrentTxn {
    /// Añade una escritura al write-set (no visible hasta commit).
    pub fn write(&mut self, table: &str, key: i64, value: &str) {
        self.writes
            .push(((table.to_string(), key), Some(value.to_string())));
    }

    /// Añade un borrado al write-set.
    pub fn delete(&mut self, table: &str, key: i64) {
        self.writes.push(((table.to_string(), key), None));
    }

    /// Write-set acumulado.
    pub fn writes(&self) -> &[((String, i64), Option<String>)] {
        &self.writes
    }
}

/// Estado MVCC concurrente respaldado por un journal de commits.
#[derive(Debug)]
pub struct ConcurrentFacade {
    path: PathBuf,
    versions: BTreeMap<(String, i64), Vec<(u64, Option<String>)>>,
    committed_seq: u64,
    conflicts: u64,
}

impl ConcurrentFacade {
    /// Abre (o crea) la fachada recuperando solo commits con marca `C`.
    ///
    /// Errors:
    ///     Texto accionable si falla la lectura del journal.
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut facade = Self {
            path: path.to_path_buf(),
            versions: BTreeMap::new(),
            committed_seq: 0,
            conflicts: 0,
        };
        if path.exists() {
            let text = fs::read_to_string(path).map_err(|e| format!("facade log: {e}"))?;
            let mut pending: BTreeMap<u64, Vec<(String, i64, Option<String>)>> = BTreeMap::new();
            for line in text.lines() {
                let parts: Vec<&str> = line.split('\t').collect();
                match parts.first().copied() {
                    Some("W") if parts.len() == 5 => {
                        let seq: u64 = parts[1].parse().map_err(|_| "seq invalida".to_string())?;
                        let key: i64 =
                            parts[3].parse().map_err(|_| "clave invalida".to_string())?;
                        let value = if parts[4] == "<DEL>" {
                            None
                        } else {
                            Some(parts[4].to_string())
                        };
                        pending
                            .entry(seq)
                            .or_default()
                            .push((parts[2].to_string(), key, value));
                    }
                    Some("C") if parts.len() == 2 => {
                        if let Ok(seq) = parts[1].parse::<u64>() {
                            if let Some(entries) = pending.remove(&seq) {
                                for (table, key, value) in entries {
                                    facade
                                        .versions
                                        .entry((table, key))
                                        .or_default()
                                        .push((seq, value));
                                }
                                facade.committed_seq = facade.committed_seq.max(seq);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(facade)
    }

    /// Último commit confirmado (visible para snapshots nuevos).
    pub fn committed_seq(&self) -> u64 {
        self.committed_seq
    }

    /// Contador de conflictos detectados.
    pub fn conflicts_total(&self) -> u64 {
        self.conflicts
    }

    /// Inicia una transacción concurrente con el snapshot actual.
    pub fn begin_concurrent(&mut self) -> ConcurrentTxn {
        ConcurrentTxn {
            snapshot_seq: self.committed_seq,
            writes: Vec::new(),
        }
    }

    /// Valida y confirma una transacción (first-committer-wins).
    ///
    /// Errors:
    ///     [`WriteConflict`] si otra transacción confirmó una clave del
    ///     write-set después del snapshot; no muta el estado.
    pub fn commit_concurrent(&mut self, txn: ConcurrentTxn) -> Result<u64, WriteConflict> {
        for ((table, key), _) in &txn.writes {
            let conflict = self
                .versions
                .get(&(table.clone(), *key))
                .is_some_and(|versions| versions.iter().any(|(seq, _)| *seq > txn.snapshot_seq));
            if conflict {
                self.conflicts += 1;
                return Err(WriteConflict {
                    key: format!("{table}:{key}"),
                });
            }
        }
        let seq = self.committed_seq + 1;
        // Journal durable: W... + C; solo se aplica al recuperar si C existe.
        let mut line = String::new();
        for ((table, key), value) in &txn.writes {
            let rendered = value.as_deref().unwrap_or("<DEL>");
            line.push_str(&format!("W\t{seq}\t{table}\t{key}\t{rendered}\n"));
        }
        line.push_str(&format!("C\t{seq}\n"));
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|e| format!("facade journal: {e}"))
            .map_err(|e| WriteConflict { key: e })?;
        file.write_all(line.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|e| WriteConflict {
                key: format!("journal: {e}"),
            })?;
        for ((table, key), value) in txn.writes {
            self.versions
                .entry((table, key))
                .or_default()
                .push((seq, value));
        }
        self.committed_seq = seq;
        Ok(seq)
    }

    /// Lee una clave como la vería un snapshot fijo.
    pub fn read_at(&self, table: &str, key: i64, snapshot_seq: u64) -> Option<String> {
        self.versions
            .get(&(table.to_string(), key))?
            .iter()
            .rev()
            .find(|(seq, _)| *seq <= snapshot_seq)
            .and_then(|(_, value)| value.clone())
    }

    /// Lee una clave en el último estado confirmado.
    pub fn read_latest(&self, table: &str, key: i64) -> Option<String> {
        self.read_at(table, key, self.committed_seq)
    }

    /// Claves vivas en un snapshot (`tabla -> claves`).
    pub fn keys_at(&self, table: &str, snapshot_seq: u64) -> BTreeSet<i64> {
        let mut keys = BTreeSet::new();
        for ((t, key), versions) in &self.versions {
            if t != table {
                continue;
            }
            let live = versions
                .iter()
                .rev()
                .find(|(seq, _)| *seq <= snapshot_seq)
                .and_then(|(_, value)| value.as_ref());
            if live.is_some() {
                keys.insert(*key);
            }
        }
        keys
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    // @spec AC-0231-01
    #[test]
    fn test_ac_0231_01_disjoint_writers_commit() {
        let dir = tempdir().expect("tempdir");
        let mut facade = ConcurrentFacade::open(&dir.path().join("facade.log")).expect("open");
        let mut t1 = facade.begin_concurrent();
        t1.write("t", 1, "uno");
        let mut t2 = facade.begin_concurrent();
        t2.write("t", 2, "dos");
        let s1 = facade.commit_concurrent(t1).expect("tx1");
        let s2 = facade.commit_concurrent(t2).expect("tx2");
        assert!(s2 > s1);
        assert_eq!(facade.read_latest("t", 1).as_deref(), Some("uno"));
        assert_eq!(facade.read_latest("t", 2).as_deref(), Some("dos"));
    }

    // @spec AC-0231-02
    #[test]
    fn test_ac_0231_02_first_committer_wins() {
        let dir = tempdir().expect("tempdir");
        let mut facade = ConcurrentFacade::open(&dir.path().join("facade.log")).expect("open");
        let mut t1 = facade.begin_concurrent();
        t1.write("t", 1, "gana");
        let mut t2 = facade.begin_concurrent();
        t2.write("t", 1, "pierde");
        facade.commit_concurrent(t1).expect("primero gana");
        let conflict = facade
            .commit_concurrent(t2)
            .expect_err("segundo conflictua");
        assert_eq!(conflict.key, "t:1");
        assert_eq!(facade.read_latest("t", 1).as_deref(), Some("gana"));
        assert_eq!(facade.conflicts_total(), 1);
    }

    // @spec AC-0231-03
    #[test]
    fn test_ac_0231_03_reader_snapshot_isolation() {
        let dir = tempdir().expect("tempdir");
        let mut facade = ConcurrentFacade::open(&dir.path().join("facade.log")).expect("open");
        let mut t1 = facade.begin_concurrent();
        t1.write("t", 1, "v1");
        facade.commit_concurrent(t1).expect("v1");
        let snapshot = facade.committed_seq();
        let mut t2 = facade.begin_concurrent();
        t2.write("t", 1, "v2");
        t2.write("t", 2, "nueva");
        facade.commit_concurrent(t2).expect("v2");
        assert_eq!(facade.read_at("t", 1, snapshot).as_deref(), Some("v1"));
        assert_eq!(facade.read_at("t", 2, snapshot), None);
        assert_eq!(facade.read_latest("t", 1).as_deref(), Some("v2"));
        assert_eq!(facade.keys_at("t", snapshot), BTreeSet::from([1]));
    }

    // @spec AC-0231-04
    #[test]
    fn test_ac_0231_04_crash_recovery_acked_only() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("facade.log");
        {
            let mut facade = ConcurrentFacade::open(&path).expect("open");
            let mut t1 = facade.begin_concurrent();
            t1.write("t", 1, "ack");
            facade.commit_concurrent(t1).expect("commit ack");
            let mut t2 = facade.begin_concurrent();
            t2.write("t", 2, "no-ack");
            // drop sin commit (crash)
        }
        let facade = ConcurrentFacade::open(&path).expect("reopen");
        assert_eq!(facade.read_latest("t", 1).as_deref(), Some("ack"));
        assert_eq!(facade.read_latest("t", 2), None, "tx sin ack no reaparece");
    }
}
