# Paquete de auditoria externa (SPEC-0250)

## Alcance

- Cifrado en reposo XChaCha20-Poly1305 + Argon2id.
- ML-KEM-768 hibrido X25519+SHA-256 (feature `post-quantum`, off por defecto).
- WAL CRC32C, recovery y checkpoint/compactacion.

## Evidencia reproducible

- KAT oficial ACVP/FIPS 203 en `crates/ruscadb-crypto/tests/post_quantum.rs`.
- Comando: `cargo test -p ruscadb-crypto --test post_quantum`.
- Cada reporte incluye el hash del commit auditado y el entorno de ejecucion.
