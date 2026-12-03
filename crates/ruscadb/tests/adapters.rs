//! Tests de adapters externos locales (SPEC-0220).
#![allow(clippy::expect_used)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::time::Duration;

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig};

fn setup(path: &std::path::Path) -> Database {
    let mut db = Database::open(DbConfig::new(path, 64)).expect("open");
    db.create_table(
        "t",
        vec![
            ColumnDef {
                name: "id".to_string(),
                col_type: ColumnType::Int,
            },
            ColumnDef {
                name: "name".to_string(),
                col_type: ColumnType::Text,
            },
        ],
    )
    .expect("create");
    db.insert(
        "t",
        ruscadb::ScalarMap::from([
            ("id".to_string(), ruscadb::ScalarValue::Int(1)),
            (
                "name".to_string(),
                ruscadb::ScalarValue::Text("uno".to_string()),
            ),
        ]),
    )
    .expect("insert");
    db
}

#[cfg(feature = "pgwire-tcp")]
#[test] // @spec AC-0220-01
fn test_ac_0220_01_pgwire_loopback() {
    use ruscadb::PgWireTcpServer;

    let dir = tempfile::tempdir().expect("dir");
    let server =
        PgWireTcpServer::bind("127.0.0.1:0", setup(&dir.path().join("pg.db"))).expect("bind");
    let address = server.local_addr().expect("addr");
    let stop = server.stop_handle();
    let handle = std::thread::spawn(move || server.serve());
    let mut client = TcpStream::connect(address).expect("connect");
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("timeout");

    let mut startup = Vec::new();
    startup.extend_from_slice(&0i32.to_be_bytes());
    startup.extend_from_slice(&196_608i32.to_be_bytes());
    startup.extend_from_slice(b"user\0test\0\0");
    let length = startup.len() as i32;
    startup[0..4].copy_from_slice(&length.to_be_bytes());
    client.write_all(&startup).expect("startup");

    let mut query = vec![b'Q'];
    let payload = b"SELECT * FROM t\0";
    query.extend_from_slice(&((payload.len() + 4) as i32).to_be_bytes());
    query.extend_from_slice(payload);
    client.write_all(&query).expect("query");
    client.write_all(&[b'X', 0, 0, 0, 4]).expect("terminate");
    let mut response = Vec::new();
    client.read_to_end(&mut response).expect("read");
    let text = String::from_utf8_lossy(&response);
    assert!(text.contains("uno"), "pgwire no devolvió la fila: {text}");
    assert!(text.contains("SELECT 1"));
    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();
}

#[cfg(feature = "otel-http")]
#[test] // @spec AC-0220-03
fn test_ac_0220_03_otlp_http() {
    use ruscadb::{OtlpHttpExporter, Span};
    use std::collections::BTreeMap;

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("addr");
    let capture = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut request = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = stream.read(&mut chunk).expect("read");
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            if let Some(position) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..position]);
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("Content-Length: "))
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0);
                if request.len() >= position + 4 + length {
                    break;
                }
            }
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .expect("response");
        request
    });
    let exporter = OtlpHttpExporter::new(format!("http://{address}/v1/traces"));
    let span = Span {
        trace_id: "0123456789abcdef".to_string(),
        span_id: "fedcba9876543210".to_string(),
        name: "select".to_string(),
        start_ms: 1,
        duration_ms: 2,
        attributes: BTreeMap::from([("db.system".to_string(), "ruscadb".to_string())]),
    };
    let bytes = exporter.export("ruscadb-edge", &[span]).expect("export");
    let request = capture.join().expect("thread");
    let text = String::from_utf8_lossy(&request);
    assert!(bytes > 0);
    assert!(text.contains("POST /v1/traces"));
    assert!(text.contains("resourceSpans"));
    assert!(text.contains("ruscadb-edge"));
}

#[cfg(feature = "kms")]
#[test] // @spec AC-0220-02
fn test_ac_0220_02_kms_fail_closed() {
    use ruscadb::{KeyProvider, KmsProvider, MissingKeyProvider};

    assert!(MissingKeyProvider.wrap(b"x").is_err());
    assert!(MissingKeyProvider.unwrap(b"x").is_err());
    let provider = KmsProvider::new(b"clave-de-prueba".to_vec());
    let wrapped = KeyProvider::wrap(&provider, b"secreto").expect("wrap");
    assert_eq!(
        KeyProvider::unwrap(&provider, &wrapped).expect("unwrap"),
        b"secreto"
    );
}

#[test] // @spec AC-0220-04
fn test_ac_0220_04_object_store_backup() {
    use ruscadb::{LocalObjectStore, S3Backup};
    use std::sync::Arc;

    let dir = tempfile::tempdir().expect("dir");
    let source = dir.path().join("source");
    std::fs::create_dir_all(&source).expect("source");
    std::fs::write(source.join("db.data"), b"datos").expect("write");
    let store = Arc::new(LocalObjectStore::new(dir.path().join("bucket")));
    let backup = S3Backup::with_store(&source, "bucket", store);
    assert_eq!(backup.upload().expect("upload"), 1);
    let restored = dir.path().join("restored");
    std::fs::create_dir_all(&restored).expect("restored");
    assert_eq!(backup.restore(&restored).expect("restore"), 1);
    assert_eq!(
        std::fs::read(restored.join("db.data")).expect("read"),
        b"datos"
    );
}

#[test] // @spec AC-0220-05
fn test_ac_0220_05_onnx_optional() {
    use ruscadb::OnnxModel;

    let model = OnnxModel::load("modelo-demo.onnx").expect("model");
    let output = model.infer(&[0.1, 0.2]).expect("infer");
    assert_eq!(output.len(), 4);
    let sum: f32 = output.iter().sum();
    assert!((sum - 1.0).abs() < 1e-5, "softmax no suma 1: {sum}");
    assert!(model.infer(&[0.1]).is_err());
}
