---
id: SPEC-0255
feature: mcp_write_guard
status: implemented
maturity: real
owner: platform-team
appetite_days: 4
boundaries:
  crates: [ruscadb-mcp, ruscadb]
  files:
    - crates/ruscadb-mcp/src/lib.rs
    - crates/ruscadb-mcp/tests/mcp_write_tools_advanced.rs
    - crates/ruscadb/src/auth.rs
  out_of_scope:
    - RBAC multi-cuenta
    - transporte HTTP
    - nuevas tools fuera de insert/update/delete/query
fr:
  - { id: FR-0255-01, desc: "las write tools MCP aplican RBAC de la fachada y son idempotentes ante RecordId inexistente" }
nf:
  - { id: NF-0255-01, desc: "el modo read-only sigue siendo el default; los errores son JSON-RPC tipados sin filtrar detalles internos" }
acceptance_criteria:
  - id: AC-0255-01
    given: servidor MCP en read_write con base en rol Read
    when: se llaman insert/update/delete
    then: "las tres se deniegan con codigo de error estable y no mutan datos"
    test: test_ac_0255_01_read_role_denies_all_writes
  - id: AC-0255-02
    given: servidor en read_write con base en rol Write o Admin
    when: se llama delete o update sobre un RecordId inexistente
    then: "la tool responde exito con false y sin error, sin crear filas"
    test: test_ac_0255_02_nonexistent_id_returns_false
  - id: AC-0255-03
    given: servidor MCP en modo lectura por defecto
    when: se listan tools
    then: "solo aparecen las de lectura y llamar a una write tool devuelve permiso denegado"
    test: test_ac_0255_03_readonly_default_lists_read_tools
exit_criteria:
  - cargo test -p ruscadb-mcp --test mcp_write_tools_advanced
  - cargo test -p ruscadb-mcp --test mcp_write_guard
  - cargo xtask check-specs
  - cargo xtask trace
---

# SPEC-0255 — Guardas RBAC e idempotencia de write tools MCP

## Outcome medible

Las tools MCP avanzadas (`insert`, `update`, `delete`) quedan verificadas
contra el rol de `Database`, documentan su idempotencia y devuelven errores
estables que Misellium pueda auditar.

## Contexto (peticion de Misellium-Edge-AI)

Misellium-Edge-AI (`docs/specs/rusca-mcp-write-tools.md`, 0039) delega en
`ruscadb mcp` y necesita que las write tools respeten RBAC y que un borrado o
update de un RecordId inexistente sea un no-op booleano. RuscaDB ya tiene
`McpServer::read_write` y tests basicos de update/delete/RBAC; falta cerrar el
contrato de idempotencia y la matriz de roles en el protocolo MCP.

## Propuesta

- Definir en la descripcion JSON-RPC de cada tool si es de lectura o escritura y comprobar `current_role()` antes de mutar.
- Hacer que update/delete sobre RecordId inexistente devuelvan `ok` con `false` (no error de servidor) y no llamen a metodos que puedan crear estado.
- Centralizar la traduccion de `RuscaError::PermissionDenied` a codigo JSON-RPC estable y cubrir la matriz Read/Write/Admin.
- Mantener `read_write=false` como default y actualizar la documentacion de tools/list.

## Riesgos y mitigacion

- La tool `insert` puede requerir admin si la politica de RBAC lo decide; documentar la matriz para no romper `Write`.
- No exponer detalles de rutas o mensajes internos en respuestas de error.

## Rollback

Revertir las guardas y documentacion; no cambia el formato en disco ni la API de `Database`.
