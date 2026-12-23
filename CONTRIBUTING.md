# Contributing to RuscaDB

Gracias por contribuir. Antes de abrir un PR ejecuta los gates locales:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo xtask check-architecture
cargo xtask check-size
cargo xtask check-unsafe
cargo xtask check-specs
cargo xtask trace
cargo xtask contract
cargo xtask audit
```

- Usa Conventional Commits en español (`feat(scope): descripción`).
- Toda feature necesita spec SDD en `specs/` con ACs testeables.
- Detalles de gates y verificación: [docs/verification.md](docs/verification.md).
- Política de seguridad: [SECURITY.md](SECURITY.md).
- Roadmap y soporte: [docs/roadmap/LTS.md](docs/roadmap/LTS.md).
