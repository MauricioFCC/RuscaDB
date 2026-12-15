//! Checkpoint/compactacion publica del WAL (SPEC-0228).
//!
//! En modo claro el WAL acumula todos los commit records aunque `.data` ya
//! tenga las paginas confirmadas. `Database::checkpoint` persiste el
//! manifiesto y reduce el `.wal` a un unico marcador `Checkpoint`, manteniendo
//! el recovery existente (idempotente y seguro ante crash).

use std::fs;

use ruscadb_core::RuscaError;
use ruscadb_wal::{Lsn, RecordKind};

use super::Database;

/// Resultado de un checkpoint de compactacion del WAL (SPEC-0228).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointReport {
    /// LSN confirmado que queda reflejado en el manifiesto.
    pub checkpoint_lsn: Lsn,
    /// Epoca logica del manifiesto tras el checkpoint.
    pub epoch: u64,
    /// Tamano del `.wal` antes de compactar, en bytes.
    pub wal_bytes_before: u64,
    /// Tamano del `.wal` tras compactar, en bytes.
    pub wal_bytes_after: u64,
}

impl Database {
    /// Ejecuta un checkpoint publico que compacta el WAL (SPEC-0228).
    ///
    /// Pasos: exige modo escritura, modo claro y ausencia de transaccion
    /// activa; sincroniza `.data`; incrementa el `epoch` del manifiesto y
    /// persiste `checkpoint_lsn = last_lsn` de forma atomica; finalmente
    /// reduce el `.wal` a un unico registro [`ruscadb_wal::RecordKind::Checkpoint`]
    /// conservando la monotonia del LSN.
    ///
    /// Es idempotente: repetir el checkpoint deja el estado logico y el
    /// tamano del WAL equivalentes (un marcador).
    ///
    /// Returns:
    ///     [`CheckpointReport`] con el LSN, la epoca y los bytes antes/despues.
    ///
    /// Errors:
    ///     [`RuscaError::ReadOnly`] si la base se abrio en solo lectura;
    ///     [`RuscaError::Unsupported`] en modo cifrado (fuera de alcance);
    ///     [`RuscaError::ActiveTransaction`] si hay una transaccion en vuelo
    ///     (sin modificar `.data`, `.wal` ni el manifiesto);
    ///     [`RuscaError::Io`] o [`RuscaError::CorruptManifest`] si falla la
    ///     persistencia del manifiesto o la compactacion del WAL.
    pub fn checkpoint(&mut self) -> Result<CheckpointReport, RuscaError> {
        self.ensure_writable("checkpoint")?;
        if self.encryption.is_some() {
            return Err(RuscaError::Unsupported(
                "checkpoint del WAL en modo cifrado (fuera de alcance de SPEC-0228)".to_string(),
            ));
        }
        if self.active_tx.is_some() {
            return Err(RuscaError::ActiveTransaction {
                operation: "checkpoint".to_string(),
            });
        }
        // `.data` debe ser durable antes de tocar el WAL: si el proceso cae
        // despues, el estado confirmado no depende del log.
        self.file.flush()?;
        self.manifest.bump_epoch();
        self.manifest.checkpoint_lsn = self.last_lsn;
        self.manifest.store(&self.manifest_path)?;
        let wal_bytes_before = fs::metadata(&self.wal_path)
            .map(|meta| meta.len())
            .unwrap_or(0);
        self.wal.compact_after_checkpoint(self.last_lsn)?;
        let wal_bytes_after = fs::metadata(&self.wal_path)
            .map(|meta| meta.len())
            .unwrap_or(0);
        Ok(CheckpointReport {
            checkpoint_lsn: self.last_lsn,
            epoch: self.manifest.epoch,
            wal_bytes_before,
            wal_bytes_after,
        })
    }

    /// Reaplica los commit records del WAL sobre `.data` (solo modo claro).
    ///
    /// Si `.data` tiene paginas, solo aplica commits con
    /// `lsn > manifest.checkpoint_lsn`: el estado hasta esa cota ya es durable
    /// en `.data` y un prefijo antiguo del WAL (p. ej. truncado parcial) no
    /// debe sobrescribirlo (SPEC-0228). Si `.data` esta vacio o se perdio,
    /// reaplica todo el WAL (recovery completo, AC-0004-02).
    ///
    /// Returns:
    ///     El LSN del ultimo commit aplicado (`0` si no se aplico ninguno).
    ///
    /// Errors:
    ///     [`RuscaError::WalCorrupt`] si un commit record esta truncado;
    ///     [`RuscaError::Io`] si falla la escritura del archivo de datos.
    pub(crate) fn replay(&mut self) -> Result<Lsn, RuscaError> {
        let floor = if self.file.page_count() == 0 {
            0
        } else {
            self.manifest.checkpoint_lsn
        };
        let mut pages = Vec::new();
        let mut last_applied = 0;
        for record in ruscadb_wal::read_records(&self.wal_path)? {
            if record.kind != RecordKind::Commit || record.lsn <= floor {
                continue;
            }
            pages.extend(super::decode_commit(&record.payload)?);
            last_applied = record.lsn;
        }
        for page in &pages {
            self.file.write_page(page)?;
        }
        self.file.flush()?;
        Ok(last_applied)
    }

    /// Adopta el LSN recuperado al abrir la base (SPEC-0228).
    ///
    /// Tras compactar, el WAL puede no contener commit records: el
    /// `checkpoint_lsn` persistido en el manifiesto es entonces la cota
    /// inferior del ultimo LSN confirmado. Deja ademas `next_lsn` del WAL por
    /// encima de esa cota para no reutilizar LSN.
    ///
    /// Args:
    ///     applied: Ultimo LSN aplicado por el recovery del WAL (`0` si no
    ///     habia commits en el log).
    ///
    /// Errors:
    ///     [`RuscaError::Io`] si el appender del WAL esta envenenado.
    pub(crate) fn adopt_recovered_lsn(&mut self, applied: Lsn) -> Result<(), RuscaError> {
        let last = applied.max(self.manifest.checkpoint_lsn);
        self.last_lsn = last;
        self.manifest.checkpoint_lsn = last;
        self.wal.ensure_next_lsn(last.saturating_add(1))
    }
}
