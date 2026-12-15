//! Vertical de ticks financieros e IoT (SPEC-0248).

use ruscadb::{Database, DbConfig};

fn main() {
    let path = std::env::temp_dir().join("ruscadb_vertical_ticks_iot.db");
    match Database::open(DbConfig::new(&path, 16)) {
        Ok(db) => {
            if let Err(error) = db.close() {
                eprintln!("vertical-ticks-iot close: {error}");
            }
        }
        Err(error) => eprintln!("vertical-ticks-iot: {error}"),
    }
}
