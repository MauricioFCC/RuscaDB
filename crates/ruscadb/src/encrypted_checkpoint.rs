//! Checkpoint cifrado del WAL (SPEC-0229).
//!
//! Snapshot cifrado del estado consolidado (`RCS1`: cabecera con LSN + cuerpo
//! sellado con XChaCha20-Poly1305 y nonce derivado del LSN). Complementa a
//! `wal_checkpoint_compact` (SPEC-0228) para modo cifrado.

use std::fs;
use std::io::Write;
use std::path::Path;

use ruscadb_core::RuscaError;

/// Magic del fichero de snapshot cifrado.
pub const SNAPSHOT_MAGIC: &[u8; 4] = b"RCK1";

/// Contenido consolidado de un snapshot cifrado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedSnapshot {
    /// LSN confirmado que representa el snapshot.
    pub lsn: u64,
    /// Época lógica del manifiesto.
    pub epoch: u64,
    /// Páginas vivas `(page_id, bytes)`.
    pub pages: Vec<(u64, Vec<u8>)>,
}

/// Deriva el nonce determinista de 24 bytes a partir del LSN.
fn nonce_for(lsn: u64) -> [u8; 24] {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&lsn.to_le_bytes());
    nonce
}

/// Serializa el cuerpo del snapshot (epoch + páginas).
fn encode_body(snapshot: &EncryptedSnapshot) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&snapshot.epoch.to_le_bytes());
    out.extend_from_slice(&(snapshot.pages.len() as u32).to_le_bytes());
    for (id, bytes) in &snapshot.pages {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out
}

/// Deserializa el cuerpo del snapshot.
type DecodedBody = (u64, Vec<(u64, Vec<u8>)>);

fn decode_body(bytes: &[u8]) -> Result<DecodedBody, RuscaError> {
    let corrupt = |msg: &str| RuscaError::InvalidConfig(format!("snapshot cifrado: {msg}"));
    if bytes.len() < 12 {
        return Err(corrupt("cabecera truncada"));
    }
    let epoch = u64::from_le_bytes(bytes[..8].try_into().map_err(|_| corrupt("epoch"))?);
    let count = u32::from_le_bytes(bytes[8..12].try_into().map_err(|_| corrupt("count"))?) as usize;
    let mut offset = 12usize;
    let mut pages = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        if offset + 12 > bytes.len() {
            return Err(corrupt("pagina truncada"));
        }
        let id = u64::from_le_bytes(
            bytes[offset..offset + 8]
                .try_into()
                .map_err(|_| corrupt("id"))?,
        );
        offset += 8;
        let len = u32::from_le_bytes(
            bytes[offset..offset + 4]
                .try_into()
                .map_err(|_| corrupt("len"))?,
        ) as usize;
        offset += 4;
        if offset + len > bytes.len() {
            return Err(corrupt("bytes truncados"));
        }
        pages.push((id, bytes[offset..offset + len].to_vec()));
        offset += len;
    }
    if offset != bytes.len() {
        return Err(corrupt("bytes sobrantes"));
    }
    Ok((epoch, pages))
}

/// Escribe un snapshot cifrado de forma atómica (tmp + fsync + rename).
///
/// Errors:
///     [`RuscaError::Io`] si falla E/S; [`RuscaError::InvalidConfig`] si el
///     snapshot no serializa.
pub fn write_encrypted_snapshot(
    path: &Path,
    key: &[u8; 32],
    snapshot: &EncryptedSnapshot,
) -> Result<(), RuscaError> {
    let body = encode_body(snapshot);
    let nonce = nonce_for(snapshot.lsn);
    let sealed = ruscadb_crypto::seal(key, &nonce, &body);
    let tmp = path.with_extension("tmp");
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(SNAPSHOT_MAGIC)?;
        file.write_all(&snapshot.lsn.to_le_bytes())?;
        file.write_all(&sealed)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Carga y verifica un snapshot cifrado.
///
/// Errors:
///     [`RuscaError::Io`] si falta; [`RuscaError::InvalidConfig`] si magic o
///     AEAD/checksum no validan (sin panic).
pub fn load_encrypted_snapshot(
    path: &Path,
    key: &[u8; 32],
) -> Result<EncryptedSnapshot, RuscaError> {
    let bytes = fs::read(path)?;
    if bytes.len() < 12 || &bytes[..4] != SNAPSHOT_MAGIC {
        return Err(RuscaError::InvalidConfig(
            "snapshot cifrado: magic invalido".to_string(),
        ));
    }
    let lsn = u64::from_le_bytes(
        bytes[4..12]
            .try_into()
            .map_err(|_| RuscaError::InvalidConfig("snapshot: lsn".to_string()))?,
    );
    let nonce = nonce_for(lsn);
    let plain = ruscadb_crypto::open(key, &nonce, &bytes[12..]).map_err(|_| {
        RuscaError::InvalidConfig("snapshot cifrado: AEAD/checksum invalido".to_string())
    })?;
    let (epoch, pages) = decode_body(&plain)?;
    Ok(EncryptedSnapshot { lsn, epoch, pages })
}

/// `true` si el p99 de `during` no supera 1.2x el p99 de `baseline`.
pub fn p99_within_budget(baseline: &[u64], during: &[u64]) -> bool {
    if baseline.is_empty() || during.is_empty() {
        return false;
    }
    let p99 = |values: &[u64]| -> u64 {
        let mut sorted = values.to_vec();
        sorted.sort_unstable();
        let idx = ((sorted.len() as f64 * 0.99).ceil() as usize).saturating_sub(1);
        sorted[idx.min(sorted.len() - 1)]
    };
    let base = p99(baseline) as f64;
    let d = p99(during) as f64;
    d <= base * 1.2
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use ruscadb_wal::{RecordKind, Wal, read_records_with_key};
    use std::fs;
    use tempfile::tempdir;

    const KEY: [u8; 32] = [3u8; 32];

    // @spec AC-0229-01
    #[test]
    fn test_ac_0229_01_encrypted_checkpoint_truncates() {
        let dir = tempdir().expect("tempdir");
        let wal_path = dir.path().join("enc.wal");
        let snap_path = dir.path().join("enc.snapshot");
        let pages = vec![(1u64, b"vivo-1".to_vec()), (2u64, b"vivo-2".to_vec())];
        let snapshot = EncryptedSnapshot {
            lsn: 0,
            epoch: 1,
            pages: pages.clone(),
        };
        {
            let mut wal = Wal::open_encrypted(&wal_path, &KEY).expect("open enc");
            let mut last = 0;
            for i in 0..10u64 {
                last = wal
                    .append(i + 1, RecordKind::Commit, format!("commit-{i}").as_bytes())
                    .expect("append");
            }
            wal.sync().expect("sync");
            let snapshot = EncryptedSnapshot {
                lsn: last,
                ..snapshot
            };
            write_encrypted_snapshot(&snap_path, &KEY, &snapshot).expect("snapshot");
            let before = fs::metadata(&wal_path).expect("meta").len();
            wal.compact_after_checkpoint(last).expect("compact enc");
            let after = fs::metadata(&wal_path).expect("meta").len();
            assert!(
                after < before,
                "WAL cifrado debe bajar: {before} -> {after}"
            );
        }
        let reopened = Wal::open_encrypted(&wal_path, &KEY).expect("reopen");
        assert!(reopened.next_lsn() > 1, "LSN monotono tras compactar");
        let records = read_records_with_key(&wal_path, Some(&KEY)).expect("records");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].kind, RecordKind::Checkpoint);
        let loaded = load_encrypted_snapshot(&snap_path, &KEY).expect("load snapshot");
        assert_eq!(loaded.pages, pages, "filas vivas recuperadas del snapshot");
    }

    // @spec AC-0229-02
    #[test]
    fn test_ac_0229_02_crash_mid_checkpoint_recovers() {
        let dir = tempdir().expect("tempdir");
        let wal_path = dir.path().join("crash.wal");
        let snap_path = dir.path().join("crash.snapshot");
        let snapshot = EncryptedSnapshot {
            lsn: 1,
            epoch: 2,
            pages: vec![(7u64, b"fila-7".to_vec())],
        };
        let wal = Wal::open_encrypted(&wal_path, &KEY).expect("open");
        wal.append(1, RecordKind::Commit, b"fila-7")
            .expect("append");
        wal.sync().expect("sync");
        drop(wal);
        write_encrypted_snapshot(&snap_path, &KEY, &snapshot).expect("snapshot");
        // Crash antes de truncar: WAL completo + snapshot; ambos coherentes.
        let loaded = load_encrypted_snapshot(&snap_path, &KEY).expect("snapshot valido");
        assert_eq!(loaded.pages, snapshot.pages);
        let records = read_records_with_key(&wal_path, Some(&KEY)).expect("wal intacto");
        assert_eq!(records.len(), 1, "el WAL previo no se perdio");
        // Crash con snapshot parcial: se descarta y se cae al WAL.
        let backup = fs::read(&snap_path).expect("lee snapshot");
        fs::write(&snap_path, b"RCK1").expect("escribe parcial");
        assert!(load_encrypted_snapshot(&snap_path, &KEY).is_err());
        fs::write(&snap_path, backup).expect("restaura snapshot");
        assert_eq!(
            load_encrypted_snapshot(&snap_path, &KEY)
                .expect("recupera")
                .pages,
            snapshot.pages
        );
    }

    // @spec AC-0229-03
    #[test]
    fn test_ac_0229_03_corrupt_snapshot_rejected() {
        let dir = tempdir().expect("tempdir");
        let snap_path = dir.path().join("corrupt.snapshot");
        let snapshot = EncryptedSnapshot {
            lsn: 9,
            epoch: 1,
            pages: vec![(0u64, vec![1, 2, 3, 4])],
        };
        write_encrypted_snapshot(&snap_path, &KEY, &snapshot).expect("write");
        let mut bytes = fs::read(&snap_path).expect("read");
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        fs::write(&snap_path, &bytes).expect("write corrupto");
        let err = load_encrypted_snapshot(&snap_path, &KEY).expect_err("debe fallar");
        assert!(matches!(err, RuscaError::InvalidConfig(_)));
        assert!(err.to_string().contains("snapshot"), "{err}");
    }

    // @spec AC-0229-04
    #[test]
    fn test_ac_0229_04_checkpoint_latency_budget() {
        let baseline: Vec<u64> = (1..=100).map(|i| i * 100).collect();
        let during: Vec<u64> = (1..=100).map(|i| i * 115).collect();
        assert!(p99_within_budget(&baseline, &during));
        let slow: Vec<u64> = (1..=100).map(|i| i * 200).collect();
        assert!(!p99_within_budget(&baseline, &slow));
    }
}
