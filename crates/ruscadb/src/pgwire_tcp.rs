//! Servidor pgwire TCP opt-in (SPEC-0220).
//!
//! Usa el codec v3 existente (`PgWireServer`) y un `TcpListener`; cada conexión
//! atiende `Startup`/`Query`/`Terminate`. No abre red salvo que se construya
//! explícitamente.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ruscadb_core::{RuscaError, ScalarValue};

use crate::database::Database;
use crate::pgwire::{BackendMessage, FrontendMessage, PgWireServer};

/// Servidor pgwire TCP.
pub struct PgWireTcpServer {
    listener: TcpListener,
    database: Arc<Mutex<Database>>,
    stop: Arc<AtomicBool>,
}

impl PgWireTcpServer {
    /// Enlaza `addr` (`127.0.0.1:0` para puerto efímero).
    pub fn bind(addr: &str, database: Database) -> Result<Self, RuscaError> {
        let listener = TcpListener::bind(addr).map_err(RuscaError::Io)?;
        listener.set_nonblocking(true).map_err(RuscaError::Io)?;
        Ok(Self {
            listener,
            database: Arc::new(Mutex::new(database)),
            stop: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Dirección local asignada.
    pub fn local_addr(&self) -> Result<std::net::SocketAddr, RuscaError> {
        self.listener.local_addr().map_err(RuscaError::Io)
    }

    /// Señal de parada (para apagar el loop desde otro hilo).
    pub fn stop_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop)
    }

    /// Atiende conexiones hasta la señal de parada.
    pub fn serve(self) -> Result<(), RuscaError> {
        while !self.stop.load(Ordering::Relaxed) {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    let database = Arc::clone(&self.database);
                    std::thread::spawn(move || {
                        let _ = handle_connection(stream, database);
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(RuscaError::Io(error)),
            }
        }
        Ok(())
    }
}

/// Atiende una conexión pgwire.
fn handle_connection(
    mut stream: TcpStream,
    database: Arc<Mutex<Database>>,
) -> Result<(), RuscaError> {
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .map_err(RuscaError::Io)?;
    send(&mut stream, &BackendMessage::AuthenticationOk)?;
    send(
        &mut stream,
        &BackendMessage::ParameterStatus("server_version".to_string(), "ruscadb".to_string()),
    )?;
    send(&mut stream, &BackendMessage::ReadyForQuery)?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(error) if error.kind() == std::io::ErrorKind::TimedOut => break,
            Err(error) => return Err(RuscaError::Io(error)),
        };
        buffer.extend_from_slice(&chunk[..read]);
        while let Ok((message, consumed)) = PgWireServer::decode_frontend(&buffer) {
            buffer.drain(..consumed);
            match message {
                FrontendMessage::Startup(_) | FrontendMessage::Sync => {
                    send(&mut stream, &BackendMessage::ReadyForQuery)?;
                }
                FrontendMessage::Terminate => return Ok(()),
                FrontendMessage::Query(sql) => {
                    let response = execute_query(&database, &sql);
                    stream.write_all(&response).map_err(RuscaError::Io)?;
                }
            }
        }
    }
    Ok(())
}

/// Ejecuta una consulta y codifica la respuesta completa.
fn execute_query(database: &Arc<Mutex<Database>>, sql: &str) -> Vec<u8> {
    let mut database = match database.lock() {
        Ok(database) => database,
        Err(_) => return error_response("lock envenenado"),
    };
    match database.execute(sql) {
        Ok(rows) => {
            let columns: Vec<&str> = rows
                .first()
                .map(|row| row.keys().map(String::as_str).collect())
                .unwrap_or_default();
            let values: Vec<Vec<Option<String>>> = rows
                .iter()
                .map(|row| row.values().map(scalar_text).collect())
                .collect();
            let tag = format!("SELECT {}", rows.len());
            PgWireServer::handle_query(&columns, &values, &tag)
        }
        Err(error) => error_response(&error.to_string()),
    }
}

/// Serializa un escalar como texto pgwire.
fn scalar_text(value: &ScalarValue) -> Option<String> {
    match value {
        ScalarValue::Null => None,
        ScalarValue::Bool(value) => Some(value.to_string()),
        ScalarValue::Int(value) => Some(value.to_string()),
        ScalarValue::UInt(value) => Some(value.to_string()),
        ScalarValue::Float(value) => Some(value.to_string()),
        ScalarValue::Text(value) => Some(value.clone()),
        ScalarValue::Bytes(value) => Some(value.iter().map(|byte| format!("{byte:02x}")).collect()),
        ScalarValue::TimestampMillis(value) => Some(value.to_string()),
    }
}

/// Envía un mensaje del backend.
fn send(stream: &mut TcpStream, message: &BackendMessage) -> Result<(), RuscaError> {
    stream
        .write_all(&PgWireServer::encode_backend(message))
        .map_err(RuscaError::Io)
}

/// Respuesta de error + ready.
fn error_response(detail: &str) -> Vec<u8> {
    let mut out = PgWireServer::encode_backend(&BackendMessage::ErrorResponse(detail.to_string()));
    out.extend(PgWireServer::encode_backend(&BackendMessage::ReadyForQuery));
    out
}
