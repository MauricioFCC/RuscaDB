# Security Policy

## Divulgación responsable

Reporta vulnerabilidades de forma privada mediante GitHub Security Advisories
(no abras issues públicos con detalles explotables). Incluye versión afectada,
reproducción mínima y superficie afectada (core, WAL, cifrado, FFI o red).

## Versiones soportadas

| Versión | Soporte |
|---|---|
| 0.1.x | desarrollo activo (soporte de seguridad best-effort) |
| < 0.1.0 | sin soporte |

## Alcance

Cifrado en reposo (XChaCha20-Poly1305, Argon2id), ML-KEM-768 híbrido, parser
RQL, WAL/crash recovery, adapters experimentales (pgwire, S3, KMS, OTLP) y
bindings C-ABI. Ver [docs/security/audit-package.md](docs/security/audit-package.md).
