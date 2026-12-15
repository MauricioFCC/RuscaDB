#![allow(clippy::collapsible_if)]
//! Sidecar compartido entre procesos para el WAL (SPEC-0232).
//!
//! Mantiene un header pequeño (`magic + last_committed_tx + checkpoint_lsn +
//! checksum`) y un registro de lectores con su último snapshot. Un lector
//! activo fija el horizonte que impide avanzar el checkpoint.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"RSH1";

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Encodea un header validado por checksum FNV-1a.
fn encode_header(last_tx: u64, checkpoint_lsn: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(28);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&last_tx.to_le_bytes());
    out.extend_from_slice(&checkpoint_lsn.to_le_bytes());
    let checksum = fnv1a(&out);
    out.extend_from_slice(&checksum.to_le_bytes());
    out
}

/// Decodifica y valida el header; error si magic o checksum fallan.
fn decode_header(bytes: &[u8]) -> Result<(u64, u64), String> {
    if bytes.len() != 28 || &bytes[..4] != MAGIC {
        return Err("sidecar: header invalido".to_string());
    }
    let stored = u64::from_le_bytes(
        bytes[20..28]
            .try_into()
            .map_err(|_| "sidecar: checksum truncado".to_string())?,
    );
    if fnv1a(&bytes[..20]) != stored {
        return Err("sidecar: checksum invalido".to_string());
    }
    let last_tx = u64::from_le_bytes(bytes[4..12].try_into().map_err(|_| "last_tx")?);
    let checkpoint_lsn =
        u64::from_le_bytes(bytes[12..20].try_into().map_err(|_| "checkpoint_lsn")?);
    Ok((last_tx, checkpoint_lsn))
}

/// Índice WAL compartido entre procesos (1 writer + N lectores).
#[derive(Debug, Clone)]
pub struct SharedWalIndex {
    path: PathBuf,
}

impl SharedWalIndex {
    /// Abre (o crea) el sidecar. Si el header está corrupto lo reconstruye
    /// desde el log de commits (`tx lsn` por línea).
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("sidecar dir: {e}"))?;
        }
        let index = Self {
            path: path.to_path_buf(),
        };
        if path.exists() {
            if index.read_header().is_err() {
                index.recover_from_log()?;
            }
        } else {
            index.write_header(0, 0)?;
        }
        Ok(index)
    }

    fn log_path(&self) -> PathBuf {
        self.path.with_extension("wal.log")
    }

    fn readers_path(&self) -> PathBuf {
        self.path.with_extension("readers")
    }

    fn read_header(&self) -> Result<(u64, u64), String> {
        let bytes = fs::read(&self.path).map_err(|e| format!("sidecar read: {e}"))?;
        decode_header(&bytes)
    }

    fn write_header(&self, last_tx: u64, checkpoint_lsn: u64) -> Result<(), String> {
        let tmp = self.path.with_extension("rshm.tmp");
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp)
                .map_err(|e| format!("sidecar tmp: {e}"))?;
            file.write_all(&encode_header(last_tx, checkpoint_lsn))
                .and_then(|_| file.sync_all())
                .map_err(|e| format!("sidecar write: {e}"))?;
        }
        fs::rename(&tmp, &self.path).map_err(|e| format!("sidecar rename: {e}"))
    }

    /// Reconstruye el header desde el log de commits confirmados.
    pub fn recover_from_log(&self) -> Result<(u64, u64), String> {
        let mut last_tx = 0u64;
        let mut last_lsn = 0u64;
        if let Ok(text) = fs::read_to_string(self.log_path()) {
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                let Some(tx) = parts.next() else { continue };
                let Some(lsn) = parts.next() else { continue };
                if let (Ok(tx), Ok(lsn)) = (tx.parse::<u64>(), lsn.parse::<u64>()) {
                    last_tx = last_tx.max(tx);
                    last_lsn = last_lsn.max(lsn);
                }
            }
        }
        self.write_header(last_tx, last_lsn)?;
        Ok((last_tx, last_lsn))
    }

    /// Último estado publicado `(last_committed_tx, checkpoint_lsn)`.
    pub fn header(&self) -> Result<(u64, u64), String> {
        self.read_header()
    }

    /// Publica un commit durable: append al log + fsync + header atómico.
    pub fn publish_commit(&self, tx_id: u64, lsn: u64) -> Result<(), String> {
        {
            let mut log = OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.log_path())
                .map_err(|e| format!("sidecar log: {e}"))?;
            writeln!(log, "{tx_id} {lsn}")
                .and_then(|_| log.sync_all())
                .map_err(|e| format!("sidecar log write: {e}"))?;
        }
        let (current_tx, current_lsn) = self.read_header().unwrap_or((0, 0));
        self.write_header(current_tx.max(tx_id), current_lsn.max(lsn))
    }

    fn read_readers(&self) -> BTreeMap<String, u64> {
        let mut readers = BTreeMap::new();
        if let Ok(text) = fs::read_to_string(self.readers_path()) {
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                if let (Some(id), Some(seen)) = (parts.next(), parts.next()) {
                    if let Ok(seen) = seen.parse::<u64>() {
                        readers.insert(id.to_string(), seen);
                    }
                }
            }
        }
        readers
    }

    fn write_readers(&self, readers: &BTreeMap<String, u64>) -> Result<(), String> {
        let mut text = String::new();
        for (id, seen) in readers {
            text.push_str(&format!("{id} {seen}\n"));
        }
        fs::write(self.readers_path(), text).map_err(|e| format!("sidecar readers: {e}"))
    }

    /// Registra un lector con el snapshot actual y devuelve ese snapshot.
    pub fn register_reader(&self, id: &str) -> Result<u64, String> {
        let (last_tx, _) = self.read_header()?;
        let mut readers = self.read_readers();
        readers.insert(id.to_string(), last_tx);
        self.write_readers(&readers)?;
        Ok(last_tx)
    }

    /// Refresca el snapshot del lector al último commit publicado.
    pub fn reader_refresh(&self, id: &str) -> Result<u64, String> {
        let (last_tx, _) = self.read_header()?;
        let mut readers = self.read_readers();
        readers.insert(id.to_string(), last_tx);
        self.write_readers(&readers)?;
        Ok(last_tx)
    }

    /// Elimina el registro de un lector.
    pub fn unregister_reader(&self, id: &str) -> Result<(), String> {
        let mut readers = self.read_readers();
        readers.remove(id);
        self.write_readers(&readers)
    }

    /// `true` si ningún lector activo retiene un snapshot antiguo.
    pub fn checkpoint_allowed(&self) -> Result<bool, String> {
        let (last_tx, _) = self.read_header()?;
        let readers = self.read_readers();
        Ok(readers.values().all(|seen| *seen >= last_tx))
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use tempfile::tempdir;

    // @spec AC-0232-01
    #[test]
    fn test_ac_0232_01_multiprocess_readers_snapshot() {
        let dir = tempdir().expect("tempdir");
        let path = Arc::new(dir.path().join("shared.rshm"));
        let writer = SharedWalIndex::open(&path).expect("writer open");
        writer.publish_commit(1, 10).expect("tx1");
        writer.publish_commit(2, 20).expect("tx2");
        let barrier = Arc::new(Barrier::new(2));
        let path_reader = Arc::clone(&path);
        let barrier_reader = Arc::clone(&barrier);
        let reader = std::thread::spawn(move || {
            let index = SharedWalIndex::open(&path_reader).expect("reader open");
            let seen = index.register_reader("proc-r1").expect("register");
            barrier_reader.wait();
            barrier_reader.wait();
            assert_eq!(index.reader_refresh("proc-r1").expect("refresh"), 3);
            seen
        });
        let snapshot = {
            barrier.wait();
            writer.publish_commit(3, 30).expect("tx3");
            barrier.wait();
            reader.join().expect("join")
        };
        assert_eq!(
            snapshot, 2,
            "el lector conserva su snapshot hasta refrescar"
        );
    }

    // @spec AC-0232-02
    #[test]
    fn test_ac_0232_02_reader_blocks_checkpoint() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("block.rshm");
        let writer = SharedWalIndex::open(&path).expect("open");
        writer.publish_commit(1, 10).expect("tx1");
        let reader = SharedWalIndex::open(&path).expect("reader");
        assert_eq!(reader.register_reader("r1").expect("reg"), 1);
        writer.publish_commit(2, 20).expect("tx2");
        assert!(
            !writer.checkpoint_allowed().expect("allowed"),
            "lector retiene tx1"
        );
        assert_eq!(reader.reader_refresh("r1").expect("refresh"), 2);
        assert!(writer.checkpoint_allowed().expect("allowed"));
        reader.unregister_reader("r1").expect("unreg");
        assert!(writer.checkpoint_allowed().expect("allowed"));
    }

    // @spec AC-0232-03
    #[test]
    fn test_ac_0232_03_crash_sidecar_recovery() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("crash.rshm");
        let index = SharedWalIndex::open(&path).expect("open");
        index.publish_commit(1, 100).expect("tx1");
        index.publish_commit(2, 200).expect("tx2");
        // Corrupción del sidecar (proceso muerto dejó header inválido).
        fs::write(&path, b"basura").expect("corrupt");
        let recovered = SharedWalIndex::open(&path).expect("reopen recupera");
        assert_eq!(recovered.header().expect("header"), (2, 200));
        recovered.publish_commit(3, 300).expect("tx3");
        assert_eq!(recovered.header().expect("header"), (3, 300));
    }
}
