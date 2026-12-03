//! Arrow Flight opt-in (SPEC-0219).
//!
//! Servidor/cliente Flight real sobre tonic para intercambiar `RecordBatch` de
//! RuscaDB. La feature `arrow-flight` queda **off por defecto**; sin ella el
//! binario no enlaza tonic ni abre sockets.
//!
//! `get_flight_info`/`get_schema`/`do_get` usan el comando del descriptor como
//! SQL RQL. `do_put` ingiere `RecordBatch` en la tabla indicada por el
//! `FlightDescriptor` (path o cmd). TLS se delega en un adapter: si se exige
//! TLS y no hay configuración, el servidor falla cerrado.

use std::sync::Arc;

use arrow::array::{ArrayRef, BooleanArray, Float64Array, Int64Array, StringArray, UInt64Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::ipc::writer::IpcWriteOptions;
use arrow::record_batch::RecordBatch;
use arrow_flight::decode::{DecodedPayload, FlightDataDecoder};
use arrow_flight::encode::FlightDataEncoderBuilder;
use arrow_flight::error::FlightError;
use arrow_flight::{
    Action, ActionType, Criteria, Empty, FlightData, FlightDescriptor, FlightEndpoint, FlightInfo,
    HandshakeRequest, HandshakeResponse, PollInfo, PutResult, SchemaAsIpc, SchemaResult, Ticket,
    flight_service_server::{FlightService, FlightServiceServer},
};
use futures::StreamExt;
use futures::stream::BoxStream;
use ruscadb_core::{RuscaError, ScalarValue};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;
use tonic::{Request, Response, Status, Streaming};

use crate::database::Database;
use crate::executor::Row;

/// Configuración del servidor Flight.
#[derive(Debug, Clone)]
pub struct FlightConfig {
    /// Dirección de escucha (`127.0.0.1:0` para puerto efímero).
    pub bind: String,
    /// Exige TLS; sin adapter TLS configurado el arranque falla cerrado.
    pub require_tls: bool,
}

impl Default for FlightConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:50051".to_string(),
            require_tls: false,
        }
    }
}

/// Servidor Flight sobre una base RuscaDB.
pub struct FlightServer {
    database: Arc<tokio::sync::Mutex<Database>>,
}

impl FlightServer {
    /// Crea el servidor.
    pub fn new(database: Database) -> Self {
        Self {
            database: Arc::new(tokio::sync::Mutex::new(database)),
        }
    }

    /// Sirve en la dirección configurada (bloquea hasta que el servidor pare).
    ///
    /// Errors:
    ///     [`RuscaError::InvalidConfig`] si `require_tls` y no hay TLS.
    pub async fn serve(self, config: FlightConfig) -> Result<(), RuscaError> {
        if config.require_tls {
            return Err(RuscaError::InvalidConfig(
                "Flight: require_tls=true sin adapter TLS configurado (fail-closed)".to_string(),
            ));
        }
        let listener = TcpListener::bind(&config.bind)
            .await
            .map_err(RuscaError::Io)?;
        self.serve_on(listener).await
    }

    /// Sirve sobre un listener ya abierto (útil para puerto efímero en tests).
    pub async fn serve_on(self, listener: TcpListener) -> Result<(), RuscaError> {
        let service = FlightServiceServer::new(self);
        Server::builder()
            .add_service(service)
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .map_err(|error| RuscaError::InvalidConfig(format!("Flight server: {error}")))
    }
}

#[tonic::async_trait]
impl FlightService for FlightServer {
    type HandshakeStream = BoxStream<'static, Result<HandshakeResponse, Status>>;
    type ListFlightsStream = BoxStream<'static, Result<FlightInfo, Status>>;
    type DoGetStream = BoxStream<'static, Result<FlightData, Status>>;
    type DoPutStream = BoxStream<'static, Result<PutResult, Status>>;
    type DoActionStream = BoxStream<'static, Result<arrow_flight::Result, Status>>;
    type ListActionsStream = BoxStream<'static, Result<ActionType, Status>>;
    type DoExchangeStream = BoxStream<'static, Result<FlightData, Status>>;

    async fn handshake(
        &self,
        _request: Request<Streaming<HandshakeRequest>>,
    ) -> Result<Response<Self::HandshakeStream>, Status> {
        Err(Status::unimplemented("Flight handshake no soportado"))
    }

    async fn list_flights(
        &self,
        _request: Request<Criteria>,
    ) -> Result<Response<Self::ListFlightsStream>, Status> {
        Err(Status::unimplemented("Flight list_flights no soportado"))
    }

    async fn get_flight_info(
        &self,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<FlightInfo>, Status> {
        let sql = descriptor_sql(request.into_inner())?;
        let rows = self.execute(&sql).await?;
        let batch = rows_to_batch(&rows).map_err(status_from_rusca)?;
        let info = FlightInfo::new()
            .try_with_schema(batch.schema().as_ref())
            .map_err(|error| Status::internal(error.to_string()))?
            .with_endpoint(FlightEndpoint::new().with_ticket(Ticket::new(sql.clone())))
            .with_descriptor(FlightDescriptor::new_cmd(sql))
            .with_total_records(rows.len() as i64);
        Ok(Response::new(info))
    }

    async fn poll_flight_info(
        &self,
        _request: Request<FlightDescriptor>,
    ) -> Result<Response<PollInfo>, Status> {
        Err(Status::unimplemented(
            "Flight poll_flight_info no soportado",
        ))
    }

    async fn get_schema(
        &self,
        request: Request<FlightDescriptor>,
    ) -> Result<Response<SchemaResult>, Status> {
        let sql = descriptor_sql(request.into_inner())?;
        let rows = self.execute(&sql).await?;
        let batch = rows_to_batch(&rows).map_err(status_from_rusca)?;
        let options = IpcWriteOptions::default();
        let result = SchemaResult::try_from(SchemaAsIpc::new(batch.schema().as_ref(), &options))
            .map_err(|error| Status::internal(error.to_string()))?;
        Ok(Response::new(result))
    }

    async fn do_get(
        &self,
        request: Request<Ticket>,
    ) -> Result<Response<Self::DoGetStream>, Status> {
        let sql = String::from_utf8(request.into_inner().ticket.to_vec())
            .map_err(|error| Status::invalid_argument(error.to_string()))?;
        let rows = self.execute(&sql).await?;
        let batch = rows_to_batch(&rows).map_err(status_from_rusca)?;
        let schema = batch.schema();
        let stream = FlightDataEncoderBuilder::new()
            .with_schema(schema)
            .build(futures::stream::iter(vec![Ok(batch)]))
            .map(|item| item.map_err(Status::from));
        Ok(Response::new(Box::pin(stream)))
    }

    async fn do_put(
        &self,
        request: Request<Streaming<FlightData>>,
    ) -> Result<Response<Self::DoPutStream>, Status> {
        let stream = request
            .into_inner()
            .map(|item| item.map_err(FlightError::from));
        let mut decoder = FlightDataDecoder::new(stream);
        let mut table = None;
        let mut inserted = 0usize;
        while let Some(decoded) = decoder.next().await {
            let decoded = decoded.map_err(Status::from)?;
            if table.is_none() {
                table = descriptor_table(decoded.inner.flight_descriptor.as_ref());
            }
            if let DecodedPayload::RecordBatch(batch) = decoded.payload {
                let table = table.clone().ok_or_else(|| {
                    Status::invalid_argument("do_put sin FlightDescriptor.path/cmd")
                })?;
                let mut database = self.database.lock().await;
                inserted += database
                    .insert_arrow_batch(&table, &batch)
                    .map_err(status_from_rusca)?
                    .len();
            }
        }
        let result = PutResult {
            app_metadata: inserted.to_string().into(),
        };
        Ok(Response::new(Box::pin(futures::stream::iter(vec![Ok(
            result,
        )]))))
    }

    async fn do_action(
        &self,
        _request: Request<Action>,
    ) -> Result<Response<Self::DoActionStream>, Status> {
        Err(Status::unimplemented("Flight do_action no soportado"))
    }

    async fn list_actions(
        &self,
        _request: Request<Empty>,
    ) -> Result<Response<Self::ListActionsStream>, Status> {
        Err(Status::unimplemented("Flight list_actions no soportado"))
    }

    async fn do_exchange(
        &self,
        _request: Request<Streaming<FlightData>>,
    ) -> Result<Response<Self::DoExchangeStream>, Status> {
        Err(Status::unimplemented("Flight do_exchange no soportado"))
    }
}

impl FlightServer {
    /// Ejecuta SQL y devuelve filas.
    async fn execute(&self, sql: &str) -> Result<Vec<Row>, Status> {
        let mut database = self.database.lock().await;
        database.execute(sql).map_err(status_from_rusca)
    }
}

/// Extrae el SQL del descriptor (cmd o primer path).
fn descriptor_sql(descriptor: FlightDescriptor) -> Result<String, Status> {
    if !descriptor.cmd.is_empty() {
        return String::from_utf8(descriptor.cmd.to_vec())
            .map_err(|error| Status::invalid_argument(error.to_string()));
    }
    descriptor
        .path
        .first()
        .cloned()
        .ok_or_else(|| Status::invalid_argument("FlightDescriptor sin cmd/path"))
}

/// Extrae la tabla destino del descriptor.
fn descriptor_table(descriptor: Option<&FlightDescriptor>) -> Option<String> {
    let descriptor = descriptor?;
    if let Some(path) = descriptor.path.first() {
        return Some(path.clone());
    }
    if !descriptor.cmd.is_empty() {
        return String::from_utf8(descriptor.cmd.to_vec()).ok();
    }
    None
}

/// Convierte un error del motor en `Status`.
fn status_from_rusca(error: RuscaError) -> Status {
    Status::internal(error.to_string())
}

/// Convierte filas de RuscaDB en un `RecordBatch` Arrow.
///
/// Infiere el tipo por la primera columna no nula; valores incompatibles se
/// envían como `NULL`. `Bytes` se serializa como texto hexadecimal.
pub fn rows_to_batch(rows: &[Row]) -> Result<RecordBatch, RuscaError> {
    if rows.is_empty() {
        return Ok(RecordBatch::new_empty(Arc::new(Schema::empty())));
    }
    let columns: Vec<String> = rows[0].keys().cloned().collect();
    let mut fields = Vec::with_capacity(columns.len());
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(columns.len());
    for column in columns {
        let kind = rows
            .iter()
            .find_map(|row| row.get(&column).map(kind_of))
            .unwrap_or(ColumnKind::Text);
        let data_type = match kind {
            ColumnKind::Int => DataType::Int64,
            ColumnKind::UInt => DataType::UInt64,
            ColumnKind::Float => DataType::Float64,
            ColumnKind::Bool => DataType::Boolean,
            ColumnKind::Text => DataType::Utf8,
        };
        fields.push(Field::new(&column, data_type.clone(), true));
        arrays.push(build_array(rows, &column, kind));
    }
    RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays)
        .map_err(|error| RuscaError::InvalidConfig(format!("Flight RecordBatch: {error}")))
}

/// Tipo lógico de una columna.
#[derive(Clone, Copy)]
enum ColumnKind {
    Int,
    UInt,
    Float,
    Bool,
    Text,
}

/// Tipo de un escalar.
fn kind_of(value: &ScalarValue) -> ColumnKind {
    match value {
        ScalarValue::Int(_) | ScalarValue::TimestampMillis(_) => ColumnKind::Int,
        ScalarValue::UInt(_) => ColumnKind::UInt,
        ScalarValue::Float(_) => ColumnKind::Float,
        ScalarValue::Bool(_) => ColumnKind::Bool,
        ScalarValue::Null | ScalarValue::Text(_) | ScalarValue::Bytes(_) => ColumnKind::Text,
    }
}

/// Construye el array de una columna.
fn build_array(rows: &[Row], column: &str, kind: ColumnKind) -> ArrayRef {
    match kind {
        ColumnKind::Int => {
            let values: Vec<Option<i64>> = rows
                .iter()
                .map(|row| match row.get(column) {
                    Some(ScalarValue::Int(value)) => Some(*value),
                    Some(ScalarValue::TimestampMillis(value)) => Some(*value),
                    _ => None,
                })
                .collect();
            Arc::new(Int64Array::from(values))
        }
        ColumnKind::UInt => {
            let values: Vec<Option<u64>> = rows
                .iter()
                .map(|row| match row.get(column) {
                    Some(ScalarValue::UInt(value)) => Some(*value),
                    _ => None,
                })
                .collect();
            Arc::new(UInt64Array::from(values))
        }
        ColumnKind::Float => {
            let values: Vec<Option<f64>> = rows
                .iter()
                .map(|row| match row.get(column) {
                    Some(ScalarValue::Float(value)) => Some(*value),
                    _ => None,
                })
                .collect();
            Arc::new(Float64Array::from(values))
        }
        ColumnKind::Bool => {
            let values: Vec<Option<bool>> = rows
                .iter()
                .map(|row| match row.get(column) {
                    Some(ScalarValue::Bool(value)) => Some(*value),
                    _ => None,
                })
                .collect();
            Arc::new(BooleanArray::from(values))
        }
        ColumnKind::Text => {
            let values: Vec<Option<String>> = rows
                .iter()
                .map(|row| match row.get(column) {
                    Some(ScalarValue::Text(value)) => Some(value.clone()),
                    Some(ScalarValue::Bytes(value)) => Some(hex_encode(value)),
                    _ => None,
                })
                .collect();
            Arc::new(StringArray::from(values))
        }
    }
}

/// Hex mínimo para bytes.
fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
