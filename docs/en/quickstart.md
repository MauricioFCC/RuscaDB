# Quickstart

```rust
use ruscadb::{Database, DbConfig};

let mut db = Database::open(DbConfig::new("app.db", 64))?;
db.execute("SELECT 1")?;
```

Next: [limits](limits.md) | [index](index.md).
