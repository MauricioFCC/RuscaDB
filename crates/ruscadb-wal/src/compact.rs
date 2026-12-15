//! Compactacion del WAL tras un checkpoint durable (SPEC-0228).
//!
//! Agrupa las operaciones de mantenimiento del log que no pertenecen al
//! camino caliente de `append`:
//! - `recover`/`recover_with_key`: recuperacion por truncado de cola rasgada.
//! - [`Wal::compact_after_checkpoint`]: reduce el WAL tras volcar el estado
//!   confirmado a `.data` y persistir el manifiesto.
//! - [`Wal::ensure_next_lsn`]: conserva la monotonia del LSN cuando se reabre
//!   un WAL compactado o vacio.

use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use ruscadb_core::RuscaError;

use super::{Lsn, RecordKind, RecoveryOutcome, Wal, scan_and_truncate_with_key};

/// Recupera el WAL truncando la cola rasgada.
///
/// Args:
///     path: Ruta del archivo de log.
///
/// Returns:
///     El resultado de la recuperacion, con la cola invalida descartada.
pub fn recover(path: impl AsRef<Path>) -> Result<RecoveryOutcome, RuscaError> {
    recover_with_key(path, None)
}

/// Recupera el WAL truncando la cola rasgada y descifrando con `key` (SPEC-0013).
///
/// Args:
///     path: Ruta del archivo de log.
///     key: Clave AEAD (`None` = modo claro).
///
/// Returns:
///     El resultado de la recuperacion, con la cola invalida descartada.
///
/// Raises:
///     [`RuscaError::WalCorrupt`] ante payload versionado sin clave o AEAD
///     invalido (sin truncar: se preserva la evidencia).
pub fn recover_with_key(
    path: impl AsRef<Path>,
    key: Option<&[u8; 32]>,
) -> Result<RecoveryOutcome, RuscaError> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(path.as_ref())?;
    scan_and_truncate_with_key(&mut file, key)
}

impl Wal {
    /// Compacta el WAL tras un checkpoint durable del motor (SPEC-0228).
    ///
    /// Deja el fichero con un unico registro [`RecordKind::Checkpoint`] cuyo
    /// payload guarda el `checkpoint_lsn` del manifiesto. El LSN del marcador
    /// continua la secuencia (`next_lsn`), de modo que reabrir el WAL conserva
    /// la monotonia y los commits posteriores no colisionan con LSN antiguos.
    ///
    /// Orden crash-safe: primero **invalida** la cabecera del primer frame
    /// (`len = 0`) y la sincroniza, luego trunca a cero y escribe el marcador.
    /// Si el proceso cae en cualquier punto, el recovery ve o el WAL antiguo
    /// completo (replay idempotente) o un WAL sin frames validos (el estado ya
    /// vive en `.data` + manifiesto), nunca un prefijo de commits antiguos.
    ///
    /// Solo modo claro: en cifrado devuelve [`RuscaError::Unsupported`].
    ///
    /// Args:
    ///     checkpoint_lsn: LSN confirmado que refleja el manifiesto.
    ///
    /// Returns:
    ///     `Ok(())` cuando el WAL compactado y el marcador son durables.
    ///
    /// Errors:
    ///     [`RuscaError::Unsupported`] en modo cifrado;
    ///     [`RuscaError::Io`] si falla la escritura, el truncado o el fsync.
    pub fn compact_after_checkpoint(&mut self, checkpoint_lsn: Lsn) -> Result<(), RuscaError> {
        if self.key.is_some() {
            return Err(RuscaError::Unsupported(
                "compactacion del WAL en modo cifrado (fuera de alcance de SPEC-0228)".to_string(),
            ));
        }
        {
            let mut appender = self.lock_appender()?;
            // Invalida el primer frame antes de truncar: un crash a mitad de la
            // compactacion nunca deja un prefijo de commits re-aplicable.
            appender.file.seek(SeekFrom::Start(0))?;
            appender.file.write_all(&[0u8; 4])?;
            appender.file.sync_all()?;
            appender.file.set_len(0)?;
            appender.file.seek(SeekFrom::Start(0))?;
            appender.file.sync_all()?;
        }
        let payload = checkpoint_lsn.to_le_bytes();
        self.append(0, RecordKind::Checkpoint, &payload)?;
        self.sync()
    }

    /// Eleva `next_lsn` al menos hasta `floor` (SPEC-0228).
    ///
    /// Necesario al reabrir un WAL compactado cuyo marcador se perdio en un
    /// crash: el manifiesto conserva el `checkpoint_lsn` y el siguiente commit
    /// debe usar un LSN mayor.
    ///
    /// Args:
    ///     floor: LSN minimo que debe asignarse al siguiente registro.
    ///
    /// Errors:
    ///     [`RuscaError::Io`] si el mutex del appender esta envenenado.
    pub fn ensure_next_lsn(&self, floor: Lsn) -> Result<(), RuscaError> {
        let mut appender = self.lock_appender()?;
        if appender.next_lsn < floor {
            appender.next_lsn = floor;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! Tests unitarios de la compactacion y la monotonia del LSN.

    use super::super::{RecordKind, Wal, read_records};
    use tempfile::tempdir;

    /// Compactar deja un unico marcador Checkpoint con LSN monotono.
    #[test]
    fn compact_leaves_checkpoint_marker_and_keeps_lsn() {
        let dir = match tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        let path = dir.path().join("w.wal");
        let mut wal = match Wal::open(&path) {
            Ok(wal) => wal,
            Err(error) => panic!("open: {error}"),
        };
        let first = match wal.append(1, RecordKind::Commit, b"a") {
            Ok(lsn) => lsn,
            Err(error) => panic!("append: {error}"),
        };
        let second = match wal.append(1, RecordKind::Commit, b"b") {
            Ok(lsn) => lsn,
            Err(error) => panic!("append: {error}"),
        };
        if let Err(error) = wal.compact_after_checkpoint(second) {
            panic!("compact: {error}");
        }
        let records = match read_records(&path) {
            Ok(records) => records,
            Err(error) => panic!("read_records: {error}"),
        };
        assert_eq!(records.len(), 1, "solo queda el marcador de checkpoint");
        assert_eq!(records[0].kind, RecordKind::Checkpoint);
        assert_eq!(records[0].payload, second.to_le_bytes());
        assert_eq!(records[0].lsn, second + 1);
        let third = match wal.append(1, RecordKind::Commit, b"c") {
            Ok(lsn) => lsn,
            Err(error) => panic!("append: {error}"),
        };
        assert!(
            third > second && third > first,
            "LSN monotono tras compactar"
        );
        drop(wal);
        let reopened = match Wal::open(&path) {
            Ok(wal) => wal,
            Err(error) => panic!("reopen: {error}"),
        };
        assert!(
            reopened.next_lsn() > third,
            "reabrir continua por encima del ultimo LSN"
        );
    }

    /// `ensure_next_lsn` eleva el siguiente LSN sin retrocederlo.
    #[test]
    fn ensure_next_lsn_is_a_floor() {
        let dir = match tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        let path = dir.path().join("floor.wal");
        let wal = match Wal::open(&path) {
            Ok(wal) => wal,
            Err(error) => panic!("open: {error}"),
        };
        if let Err(error) = wal.ensure_next_lsn(50) {
            panic!("ensure: {error}");
        }
        assert_eq!(wal.next_lsn(), 50);
        if let Err(error) = wal.ensure_next_lsn(10) {
            panic!("ensure: {error}");
        }
        assert_eq!(wal.next_lsn(), 50, "no retrocede el LSN");
    }
}
