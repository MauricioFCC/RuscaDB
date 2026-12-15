//! Checkpoint/compactacion publica del WAL (SPEC-0228).
//!
//! Ejercita la superficie publica de `Database::checkpoint` en modo claro,
//! los escenarios de crash simulados y los rechazos tipados (tx activa,
//! cifrado, solo lectura).

#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::fs;
use std::path::{Path, PathBuf};

use ruscadb::{ColumnDef, ColumnType, Database, DbConfig, EncryptionConfig, RuscaError};
use ruscadb_wal::{RecordKind, read_records, verify};

/// Crea la base con la tabla `t (id INT, v TEXT)` lista para inserts.
fn setup(path: &Path) -> Database {
    let mut database = Database::open(DbConfig::new(path, 64)).expect("open");
    database
        .create_table(
            "t",
            vec![
                ColumnDef {
                    name: "id".to_string(),
                    col_type: ColumnType::Int,
                },
                ColumnDef {
                    name: "v".to_string(),
                    col_type: ColumnType::Text,
                },
            ],
        )
        .expect("create_table");
    database
}

/// Inserta una fila (autocommit) con `id` y texto derivado.
fn insert_row(database: &mut Database, id: i64) {
    database
        .execute(&format!(
            "INSERT INTO t (id, v) VALUES ({id}, 'valor-{id}')"
        ))
        .expect("insert");
}

/// Cuenta las filas visibles de `t` via SQL.
fn count_rows(database: &mut Database) -> usize {
    database.execute("SELECT * FROM t").expect("select").len()
}

/// Rutas derivadas del fichero de datos.
fn derived_paths(data: &Path) -> (PathBuf, PathBuf) {
    (
        data.with_extension("wal"),
        data.with_extension("manifest.json"),
    )
}

/// Lee el contenido de los tres ficheros persistidos (data, wal, manifest).
fn snapshot_files(data: &Path) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let (wal, manifest) = derived_paths(data);
    (
        fs::read(data).expect("lee .data"),
        fs::read(&wal).expect("lee .wal"),
        fs::read(&manifest).expect("lee manifest"),
    )
}

/// AC-0228-01: el checkpoint compacta el WAL y el estado sobrevive al reopen.
#[test]
// @spec AC-0228-01
fn test_ac_0228_01_checkpoint_compacts_wal_and_reopens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("ckpt.data");
    let (wal_path, _) = derived_paths(&data);
    let (before, lsn, after) = {
        let mut database = setup(&data);
        for id in 0..30 {
            insert_row(&mut database, id);
        }
        assert_eq!(
            count_rows(&mut database),
            30,
            "30 filas antes del checkpoint"
        );
        let before = fs::metadata(&wal_path).expect("metadata .wal").len();
        assert!(before > 0, "el WAL acumula commits antes del checkpoint");
        let report = database.checkpoint().expect("checkpoint");
        assert_eq!(report.wal_bytes_before, before, "bytes antes reportados");
        assert!(
            report.wal_bytes_after < before,
            "el WAL debe bajar: {} -> {}",
            report.wal_bytes_before,
            report.wal_bytes_after
        );
        assert!(
            report.wal_bytes_after > 0 && report.wal_bytes_after <= 64,
            "tras compactar solo queda el marcador Checkpoint ({} bytes)",
            report.wal_bytes_after
        );
        let on_disk = fs::metadata(&wal_path).expect("metadata .wal").len();
        assert_eq!(on_disk, report.wal_bytes_after, "tamano real del .wal");
        assert_eq!(report.checkpoint_lsn, database.last_lsn());
        assert!(report.checkpoint_lsn > 0, "hubo commits con LSN");
        assert!(report.epoch >= 1, "el manifiesto avanzo de epoca");
        // Idempotencia: un segundo checkpoint deja el mismo estado y tamano.
        let again = database.checkpoint().expect("segundo checkpoint");
        assert_eq!(again.wal_bytes_after, report.wal_bytes_after);
        assert_eq!(again.checkpoint_lsn, report.checkpoint_lsn);
        assert_eq!(count_rows(&mut database), 30);
        database.close().expect("close");
        (before, report.checkpoint_lsn, report.wal_bytes_after)
    };
    let records = read_records(&wal_path).expect("read_records");
    assert_eq!(records.len(), 1, "solo el marcador tras compactar");
    assert_eq!(records[0].kind, RecordKind::Checkpoint);
    let mut reopened = Database::open(DbConfig::new(&data, 64)).expect("reopen");
    assert_eq!(
        count_rows(&mut reopened),
        30,
        "estado logico identico tras reopen"
    );
    assert_eq!(
        reopened.manifest().checkpoint_lsn,
        lsn,
        "el manifiesto conserva el checkpoint_lsn"
    );
    assert_eq!(
        fs::metadata(&wal_path).expect("metadata .wal").len(),
        after,
        "el WAL no crece al reabrir"
    );
    assert!(after < before);
    // Un commit posterior al checkpoint sigue funcionando y crece el WAL.
    insert_row(&mut reopened, 99);
    assert_eq!(count_rows(&mut reopened), 31);
    assert!(fs::metadata(&wal_path).expect("metadata .wal").len() > after);
    reopened.close().expect("close reopened");
    let mut last = Database::open(DbConfig::new(&data, 64)).expect("reopen final");
    assert_eq!(count_rows(&mut last), 31, "el commit posterior persiste");
}

/// AC-0228-02: un crash a mitad del checkpoint no pierde commits y recovery
/// trunca la cola corrupta en el ultimo frame valido.
#[test]
// @spec AC-0228-02
fn test_ac_0228_02_crash_mid_checkpoint_recovery() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("crash.data");
    let (wal_path, _) = derived_paths(&data);
    {
        let mut database = setup(&data);
        for id in 0..12 {
            insert_row(&mut database, id);
        }
        database.close().expect("close");
    }
    let old_wal = fs::read(&wal_path).expect("lee WAL viejo");
    assert!(old_wal.len() > 100, "WAL con varios frames");
    let checkpoint_lsn = {
        let mut database = Database::open(DbConfig::new(&data, 64)).expect("reopen");
        let report = database.checkpoint().expect("checkpoint");
        database.close().expect("close");
        report.checkpoint_lsn
    };
    let compacted = fs::read(&wal_path).expect("lee WAL compactado");
    assert!(
        compacted.len() < old_wal.len(),
        "el checkpoint reduce el WAL"
    );

    // (a) Copia previa completa del WAL (crash antes de compactar): el replay
    // es idempotente y no pierde ni duplica commits.
    fs::write(&wal_path, &old_wal).expect("restaura copia previa");
    {
        let mut database = Database::open(DbConfig::new(&data, 64)).expect("reopen copia previa");
        assert_eq!(count_rows(&mut database), 12, "copia previa: 12 filas");
        assert_eq!(database.manifest().checkpoint_lsn, checkpoint_lsn);
        database.close().expect("close");
    }

    // (b) WAL truncado a mitad de su ultimo frame: recovery trunca la cola en
    // el ultimo frame valido y el .data ya confirmado no retrocede.
    let torn = &old_wal[..old_wal.len() - 3];
    fs::write(&wal_path, torn).expect("escribe WAL rasgado");
    let before = verify(&wal_path, None).expect("verify antes");
    assert!(before.trailing_bytes > 0, "hay cola rasgada que truncar");
    {
        let mut database = Database::open(DbConfig::new(&data, 64)).expect("reopen rasgado");
        assert_eq!(count_rows(&mut database), 12, "sin perder commits previos");
        assert_eq!(
            fs::metadata(&wal_path).expect("metadata").len(),
            before.valid_offset as u64,
            "el WAL se trunca en el ultimo frame valido"
        );
        database.close().expect("close");
    }
    let after = verify(&wal_path, None).expect("verify despues");
    assert_eq!(after.trailing_bytes, 0, "cola truncada por recovery");

    // (c) Crash justo tras invalidar la cabecera del primer frame: el WAL no
    // tiene frames validos y el estado sobrevive en .data + manifiesto.
    let mut invalidated = old_wal.clone();
    invalidated[..4].copy_from_slice(&[0u8; 4]);
    fs::write(&wal_path, &invalidated).expect("escribe WAL invalidado");
    {
        let mut database = Database::open(DbConfig::new(&data, 64)).expect("reopen invalidado");
        assert_eq!(count_rows(&mut database), 12, "estado desde .data");
        assert_eq!(
            fs::metadata(&wal_path).expect("metadata").len(),
            0,
            "sin frames validos el recovery trunca a cero"
        );
        assert_eq!(database.manifest().checkpoint_lsn, checkpoint_lsn);
        // El siguiente commit mantiene el LSN monotono sobre el checkpoint.
        insert_row(&mut database, 100);
        assert!(
            database.last_lsn() > checkpoint_lsn,
            "next_lsn se eleva por encima del checkpoint_lsn"
        );
        assert_eq!(count_rows(&mut database), 13);
        database.close().expect("close");
    }
    let mut reopened = Database::open(DbConfig::new(&data, 64)).expect("reopen final");
    assert_eq!(
        count_rows(&mut reopened),
        13,
        "commit posterior al crash persiste"
    );
    drop(reopened);

    // (d) Marcador compactado rasgado: recovery lo trunca y no pierde filas.
    let truncated_marker = &compacted[..compacted.len() / 2];
    fs::write(&wal_path, truncated_marker).expect("escribe marcador rasgado");
    let mut reopened = Database::open(DbConfig::new(&data, 64)).expect("reopen marcador");
    assert_eq!(count_rows(&mut reopened), 13);
    assert_eq!(
        fs::metadata(&wal_path).expect("metadata").len(),
        0,
        "marcador rasgado se trunca"
    );
}

/// AC-0228-03: con transaccion activa el checkpoint falla tipado y no toca
/// `.data`, `.wal` ni el manifiesto.
#[test]
// @spec AC-0228-03
fn test_ac_0228_03_active_tx_rejected_without_mutation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("tx.data");
    let mut database = setup(&data);
    insert_row(&mut database, 1);
    let tx = database.begin();
    assert_eq!(database.active_tx(), Some(tx));
    let before = snapshot_files(&data);
    let error = database.checkpoint().expect_err("debe rechazar tx activa");
    match error {
        RuscaError::ActiveTransaction { ref operation } => {
            assert_eq!(operation, "checkpoint");
            assert_eq!(error.code(), "ACTIVE_TRANSACTION");
        }
        other => panic!("esperaba ActiveTransaction, llego {other:?}"),
    }
    let after = snapshot_files(&data);
    assert_eq!(after.0, before.0, ".data intacto");
    assert_eq!(after.1, before.1, ".wal intacto");
    assert_eq!(after.2, before.2, "manifiesto intacto");
    assert_eq!(database.active_tx(), Some(tx), "la tx sigue activa");
    database.rollback().expect("rollback");
    assert_eq!(database.active_tx(), None);
}

/// AC-0228-04: cifrado devuelve Unsupported y solo lectura ReadOnly, sin
/// modificar archivos.
#[test]
// @spec AC-0228-04
fn test_ac_0228_04_encrypted_and_readonly_rejected() {
    // Modo cifrado: fuera de alcance -> Unsupported.
    let dir = tempfile::tempdir().expect("tempdir");
    let encrypted = dir.path().join("enc.data");
    let key = [7u8; 32];
    {
        let mut config = DbConfig::new(&encrypted, 64);
        config.encryption = Some(EncryptionConfig::new(key));
        let mut database = Database::open(config).expect("open cifrado");
        database
            .create_table(
                "t",
                vec![ColumnDef {
                    name: "id".to_string(),
                    col_type: ColumnType::Int,
                }],
            )
            .expect("create_table");
        database
            .execute("INSERT INTO t (id) VALUES (1)")
            .expect("insert");
        let before = snapshot_files(&encrypted);
        let error = database.checkpoint().expect_err("cifrado no soportado");
        assert!(matches!(error, RuscaError::Unsupported(_)));
        assert_eq!(error.code(), "UNSUPPORTED");
        let after = snapshot_files(&encrypted);
        assert_eq!(after.0, before.0, ".data cifrado intacto");
        assert_eq!(after.1, before.1, ".wal cifrado intacto");
        assert_eq!(after.2, before.2, "manifiesto cifrado intacto");
        database.close().expect("close cifrado");
    }

    // Solo lectura: operacion de escritura -> ReadOnly.
    let readonly = dir.path().join("ro.data");
    {
        let mut database = setup(&readonly);
        insert_row(&mut database, 1);
        database.close().expect("close");
    }
    let before = snapshot_files(&readonly);
    let mut database =
        Database::open_readonly(DbConfig::new(&readonly, 64)).expect("open_readonly");
    let error = database.checkpoint().expect_err("solo lectura");
    match error {
        RuscaError::ReadOnly { ref operation } => {
            assert_eq!(operation, "checkpoint");
            assert_eq!(error.code(), "READ_ONLY");
        }
        other => panic!("esperaba ReadOnly, llego {other:?}"),
    }
    let after = snapshot_files(&readonly);
    assert_eq!(after.0, before.0, ".data intacto en solo lectura");
    assert_eq!(after.1, before.1, ".wal intacto en solo lectura");
    assert_eq!(after.2, before.2, "manifiesto intacto en solo lectura");
}
