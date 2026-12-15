#!/usr/bin/env bash
# Verifica firmas cosign de los assets del release (SPEC-0250).
set -euo pipefail
DIST="${1:-dist}"
cosign verify-blob \
  --bundle "${DIST}/SHA256SUMS.bundle" \
  --certificate-identity-regexp '^https://github.com/.*' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  "${DIST}/SHA256SUMS"
