//! Vertical de memoria de agentes (SPEC-0248).

use ruscadb::{Database, DbConfig};

fn main() {
    let path = std::env::temp_dir().join("ruscadb_vertical_agent_memory.db");
    match Database::open(DbConfig::new(&path, 16)) {
        Ok(db) => {
            if let Err(error) = db.close() {
                eprintln!("vertical-agent-memory close: {error}");
            }
        }
        Err(error) => eprintln!("vertical-agent-memory: {error}"),
    }
}
