//! Servidor pgwire TCP opt-in (SPEC-0220/0224).
//!
//! Usa el codec v3 existente (`PgWireServer`) y un `TcpListener`; cada conexión
//! atiende `Startup`/`Query`/`Terminate`. Soporta password cleartext (estándar
//! pgwire) y TLS opt-in con rustls. Sin configuración, el comportamiento sigue
//! siendo loopback sin auth.

use std::io::{Read, Write};
use std::net::TcpListener;
#[cfg(feature = "pgwire-tls")]
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ruscadb_core::{RuscaError, ScalarValue};

use crate::database::Database;
use crate::pgwire::{BackendMessage, FrontendMessage, PgWireServer};

/// Credenciales de autenticación pgwire.
#[derive(Debug, Clone)]
pub struct PgWireAuth {
    /// Usuario esperado en el startup.
    pub user: String,
    /// Password esperado en el mensaje `p`.
    pub password: String,
}

impl PgWireAuth {
    /// Crea credenciales.
    pub fn new(user: impl Into<String>, password: impl Into<String>) -> Self {
        Self {
            user: user.into(),
            password: password.into(),
        }
    }
}

/// Servidor pgwire TCP.
pub struct PgWireTcpServer {
    listener: TcpListener,
    database: Arc<Mutex<Database>>,
    stop: Arc<AtomicBool>,
    auth: Option<Arc<PgWireAuth>>,
    #[cfg(feature = "pgwire-tls")]
    tls: Option<Arc<rustls::ServerConfig>>,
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
            auth: None,
            #[cfg(feature = "pgwire-tls")]
            tls: None,
        })
    }

    /// Exige usuario/password antes de aceptar queries.
    pub fn with_auth(mut self, auth: PgWireAuth) -> Self {
        self.auth = Some(Arc::new(auth));
        self
    }

    /// Exige TLS con el certificado/clave PEM dados.
    #[cfg(feature = "pgwire-tls")]
    pub fn with_tls(
        mut self,
        cert: impl AsRef<std::path::Path>,
        key: impl AsRef<std::path::Path>,
    ) -> Result<Self, RuscaError> {
        let config =
            crate::observability::TlsConfig::from_paths(cert, key).map_err(RuscaError::Io)?;
        let config = crate::observability::build_tls_config(&config).map_err(RuscaError::Io)?;
        self.tls = Some(config);
        Ok(self)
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
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let database = Arc::clone(&self.database);
                    let auth = self.auth.clone();
                    #[cfg(feature = "pgwire-tls")]
                    let tls = self.tls.clone();
                    std::thread::spawn(move || {
                        #[cfg(feature = "pgwire-tls")]
                        if let Some(config) = tls {
                            if let Err(error) = handle_tls(stream, database, auth, config) {
                                eprintln!("pgwire tls error: {error}");
                            }
                            return;
                        }
                        if let Err(error) = handle_connection(stream, database, auth) {
                            eprintln!("pgwire conn error: {error}");
                        }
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

/// Atiende una conexión pgwire (plaintext).
fn handle_connection<S>(
    mut stream: S,
    database: Arc<Mutex<Database>>,
    auth: Option<Arc<PgWireAuth>>,
) -> Result<(), RuscaError>
where
    S: Read + Write,
{
    let mut buffer = Vec::new();
    let Some(FrontendMessage::Startup(parameters)) = next_message(&mut stream, &mut buffer)? else {
        return Ok(());
    };
    if let Some(auth) = auth {
        if parameters.get("user") != Some(&auth.user) {
            send(
                &mut stream,
                &BackendMessage::ErrorResponse("usuario inválido".to_string()),
            )?;
            return Ok(());
        }
        send(
            &mut stream,
            &BackendMessage::AuthenticationCleartextPassword,
        )?;
        let Some(FrontendMessage::Password(password)) = next_message(&mut stream, &mut buffer)?
        else {
            return Ok(());
        };
        if password != auth.password {
            send(
                &mut stream,
                &BackendMessage::ErrorResponse("password inválido".to_string()),
            )?;
            return Ok(());
        }
    }
    send(&mut stream, &BackendMessage::AuthenticationOk)?;
    send(
        &mut stream,
        &BackendMessage::ParameterStatus("server_version".to_string(), "ruscadb".to_string()),
    )?;
    send(&mut stream, &BackendMessage::ReadyForQuery)?;
    while let Some(message) = next_message(&mut stream, &mut buffer)? {
        match message {
            FrontendMessage::Startup(_) | FrontendMessage::Sync | FrontendMessage::Password(_) => {
                send(&mut stream, &BackendMessage::ReadyForQuery)?;
            }
            FrontendMessage::Terminate => return Ok(()),
            FrontendMessage::Query(sql) => {
                let response = execute_query(&database, &sql);
                stream.write_all(&response).map_err(RuscaError::Io)?;
            }
        }
    }
    Ok(())
}

/// Atiende una conexión TLS.
#[cfg(feature = "pgwire-tls")]
fn handle_tls(
    stream: TcpStream,
    database: Arc<Mutex<Database>>,
    auth: Option<Arc<PgWireAuth>>,
    config: Arc<rustls::ServerConfig>,
) -> Result<(), RuscaError> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(RuscaError::Io)?;
    let connection = rustls::ServerConnection::new(config)
        .map_err(|error| RuscaError::Io(std::io::Error::other(error)))?;
    let mut tls = rustls::StreamOwned::new(connection, stream);
    let result = handle_connection(&mut tls, database, auth);
    tls.conn.send_close_notify();
    let _ = tls.flush();
    result
}

/// Lee el siguiente mensaje completo del frontend.
fn next_message<S: Read>(
    stream: &mut S,
    buffer: &mut Vec<u8>,
) -> Result<Option<FrontendMessage>, RuscaError> {
    loop {
        if let Ok((message, consumed)) = PgWireServer::decode_frontend(buffer) {
            buffer.drain(..consumed);
            return Ok(Some(message));
        }
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk).map_err(RuscaError::Io)?;
        if read == 0 {
            return Ok(None);
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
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
fn send<S: Write>(stream: &mut S, message: &BackendMessage) -> Result<(), RuscaError> {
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
