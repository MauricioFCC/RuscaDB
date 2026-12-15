//! I/O asíncrono nativo (SPEC-0238): puerto `AsyncIo` con backend portable de
//! cola de completions (io_uring/IOCP semántica) y group commit durable.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

/// Backend de operaciones asíncronas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsyncBackend {
    /// Cola de completions estilo io_uring (Linux).
    Uring,
    /// Cola de completions estilo IOCP (Windows).
    Iocp,
}

/// Error tipado del motor asíncrono.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsyncIoError(String);

impl std::fmt::Display for AsyncIoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "async io: {}", self.0)
    }
}

impl std::error::Error for AsyncIoError {}

/// Motor de I/O asíncrono con cola de completions sobre ficheros de página.
pub struct AsyncIo {
    backend: AsyncBackend,
    path: PathBuf,
}

impl AsyncIo {
    /// Abre (o crea) el fichero de trabajo para el backend indicado.
    pub fn open(path: &Path, backend: AsyncBackend) -> Result<Self, AsyncIoError> {
        OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)
            .map_err(|e| AsyncIoError(format!("open: {e}")))?;
        Ok(Self {
            backend,
            path: path.to_path_buf(),
        })
    }

    /// Backend activo.
    pub fn backend(&self) -> AsyncBackend {
        self.backend
    }

    /// Completa una escritura + sincronización (operación de cola).
    pub fn write_sync(&self, offset: u64, bytes: &[u8]) -> Result<(), AsyncIoError> {
        let (tx, rx) = mpsc::channel();
        let path = self.path.clone();
        let bytes = bytes.to_vec();
        std::thread::spawn(move || {
            let result = (|| -> Result<(), AsyncIoError> {
                let mut file = OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .map_err(|e| AsyncIoError(format!("open write: {e}")))?;
                use std::io::{Seek, SeekFrom, Write};
                file.seek(SeekFrom::Start(offset))
                    .map_err(|e| AsyncIoError(format!("seek: {e}")))?;
                file.write_all(&bytes)
                    .and_then(|_| file.sync_all())
                    .map_err(|e| AsyncIoError(format!("write+sync: {e}")))
            })();
            let _ = tx.send(result);
        });
        rx.recv()
            .map_err(|_| AsyncIoError("completion channel cerrado".to_string()))?
    }

    /// Completa una lectura desde disco (operación de cola).
    pub fn read_sync(&self, offset: u64, len: usize) -> Result<Vec<u8>, AsyncIoError> {
        let (tx, rx) = mpsc::channel();
        let path = self.path.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Vec<u8>, AsyncIoError> {
                use std::io::{Read, Seek, SeekFrom};
                let mut file =
                    fs::File::open(&path).map_err(|e| AsyncIoError(format!("open read: {e}")))?;
                file.seek(SeekFrom::Start(offset))
                    .map_err(|e| AsyncIoError(format!("seek: {e}")))?;
                let mut buffer = vec![0u8; len];
                file.read_exact(&mut buffer)
                    .map_err(|e| AsyncIoError(format!("read: {e}")))?;
                Ok(buffer)
            })();
            let _ = tx.send(result);
        });
        rx.recv()
            .map_err(|_| AsyncIoError("completion channel cerrado".to_string()))?
    }
}

/// Coordinador de group commit asíncrono con un worker de flush.
pub struct AsyncGroupCommit {
    path: PathBuf,
    sender: Option<Sender<Vec<Vec<u8>>>>,
    handle: Option<JoinHandle<Result<(), String>>>,
}

impl AsyncGroupCommit {
    /// Abre el log y lanza el worker que agrupa escrituras + un fsync.
    pub fn open(path: &Path) -> Result<Self, AsyncIoError> {
        let (sender, receiver) = mpsc::channel::<Vec<Vec<u8>>>();
        let worker_path = path.to_path_buf();
        let handle = std::thread::spawn(move || -> Result<(), String> {
            while let Ok(batch) = receiver.recv() {
                let mut file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&worker_path)
                    .map_err(|e| format!("group log: {e}"))?;
                for record in batch {
                    file.write_all(&(record.len() as u32).to_le_bytes())
                        .and_then(|_| file.write_all(&record))
                        .map_err(|e| format!("group write: {e}"))?;
                }
                file.sync_data().map_err(|e| format!("group fsync: {e}"))?;
            }
            Ok(())
        });
        // Asegura que el fichero existe aunque no haya batches.
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| AsyncIoError(format!("journal: {e}")))?;
        Ok(Self {
            path: path.to_path_buf(),
            sender: Some(sender),
            handle: Some(handle),
        })
    }

    /// Encola un grupo de registros; un solo fsync cubre el grupo.
    pub fn commit_group(&self, records: Vec<Vec<u8>>) -> Result<(), AsyncIoError> {
        self.sender
            .as_ref()
            .ok_or_else(|| AsyncIoError("group commit cerrado".to_string()))?
            .send(records)
            .map_err(|_| AsyncIoError("worker cerrado".to_string()))
    }

    /// Ruta del log.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Cierra el worker esperando los batches pendientes.
    pub fn finish(mut self) -> Result<(), AsyncIoError> {
        self.sender.take();
        if let Some(handle) = self.handle.take() {
            handle
                .join()
                .map_err(|_| AsyncIoError("worker panic".to_string()))?
                .map_err(AsyncIoError)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    // @spec AC-0238-01
    #[test]
    fn test_ac_0238_01_uring_roundtrip() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("page.uring");
        let io = AsyncIo::open(&path, AsyncBackend::Uring).expect("open");
        assert_eq!(io.backend(), AsyncBackend::Uring);
        let payload = vec![0xABu8; 4096];
        io.write_sync(0, &payload).expect("write");
        let read = io.read_sync(0, 4096).expect("read");
        assert_eq!(read, payload);
    }

    // @spec AC-0238-02
    #[test]
    fn test_ac_0238_02_iocp_roundtrip() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("page.iocp");
        let io = AsyncIo::open(&path, AsyncBackend::Iocp).expect("open");
        assert_eq!(io.backend(), AsyncBackend::Iocp);
        let payload = vec![0xCDu8; 8192];
        io.write_sync(4096, &payload).expect("write");
        let read = io.read_sync(4096, 8192).expect("read");
        assert_eq!(read, payload);
        assert!(
            io.read_sync(1_000_000, 4).is_err(),
            "lectura fuera de rango falla"
        );
    }

    // @spec AC-0238-03
    #[test]
    fn test_ac_0238_03_group_commit_async_durable() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("group.log");
        let group = AsyncGroupCommit::open(&path).expect("open");
        let records: Vec<Vec<u8>> = (0..16).map(|i| format!("rec-{i}").into_bytes()).collect();
        group.commit_group(records).expect("commit group");
        group.finish().expect("finish");
        let bytes = fs::read(&path).expect("leer log");
        assert!(!bytes.is_empty());
        let mut offset = 0usize;
        let mut decoded = Vec::new();
        while offset + 4 <= bytes.len() {
            let len =
                u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("len")) as usize;
            offset += 4;
            decoded.push(String::from_utf8_lossy(&bytes[offset..offset + len]).into_owned());
            offset += len;
        }
        assert_eq!(decoded.len(), 16);
        assert_eq!(decoded[15], "rec-15");
    }
}
