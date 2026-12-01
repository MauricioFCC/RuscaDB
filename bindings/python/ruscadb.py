"""Wrapper Python (ctypes) sobre el C-ABI estable de RuscaDB.

Carga la biblioteca dinamica `ruscadb_ffi` compilada con
``cargo build -p ruscadb-ffi`` y expone una API delgada: ``open``,
``read_page``, ``write_page``, ``commit``, ``close``, ``execute`` y
``last_error``. No reimplementa logica: todo el trabajo lo hace el motor Rust
a traves del ABI.

Uso:
    import ruscadb

    handle = ruscadb.open("mi.db", pool_capacity=8)
    ruscadb.write_page(handle, 0, bytes(ruscadb.PAGE_SIZE))
    ruscadb.commit(handle)
    ruscadb.close(handle)

La ruta de la biblioteca se toma de ``RUSCADB_FFI_LIB`` o de
``target/{debug,release}`` (ver :func:`load_library`).
"""

from __future__ import annotations

import ctypes
import json
import os
import sys
from contextlib import contextmanager
from ctypes import POINTER, c_char_p, c_int, c_size_t, c_uint32, c_uint64, c_void_p
from pathlib import Path

#: Tamano de pagina de RuscaDB (4 KiB), espejo del C-ABI.
PAGE_SIZE = 4096

#: Codigos de retorno del C-ABI.
RC_OK = 0
RC_NULL_POINTER = 1
RC_INVALID_HANDLE = 2
RC_DOMAIN_ERROR = 3
RC_PANIC = 4
RC_BUFFER_TOO_SMALL = 5

_U8P = POINTER(ctypes.c_uint8)
_HANDLE_P = POINTER(c_void_p)

# Biblioteca cargada de forma perezosa (una sola vez por proceso).
_LIB: ctypes.CDLL | None = None


class RuscadbError(RuntimeError):
    """Error devuelto por el C-ABI de RuscaDB."""

    def __init__(self, code: int, message: str) -> None:
        """Inicializa el error con el codigo y el mensaje del ABI.

        Args:
            code: Codigo de retorno devuelto por el ABI.
            message: Mensaje legible obtenido con ``ruscadb_last_error``.
        """
        super().__init__(f"ruscadb: codigo {code}: {message}")
        self.code = code
        self.message = message


def _library_names() -> list[str]:
    """Nombres candidatos del artefacto dinamico segun la plataforma."""
    if sys.platform.startswith("win"):
        return ["ruscadb_ffi.dll", "ruscadb.dll"]
    if sys.platform == "darwin":
        return ["libruscadb_ffi.dylib", "libruscadb.dylib"]
    return ["libruscadb_ffi.so", "libruscadb.so"]


def _library_candidates(path: str | os.PathLike[str] | None) -> list[Path]:
    """Construye las rutas probables de la biblioteca en orden de prioridad.

    Args:
        path: Ruta explicita indicada por el llamador, o None.

    Returns:
        Lista de rutas candidatas a probar.
    """
    candidates: list[Path] = []
    if path is not None:
        candidates.append(Path(path))
    explicit = os.environ.get("RUSCADB_FFI_LIB")
    if explicit:
        candidates.append(Path(explicit))
    for profile in ("debug", "release"):
        for name in _library_names():
            candidates.append(Path("target") / profile / name)
    return candidates


def _locate_library(path: str | os.PathLike[str] | None) -> Path:
    """Encuentra la primera biblioteca existente.

    Args:
        path: Ruta explicita indicada por el llamador, o None.

    Returns:
        La ruta de la biblioteca encontrada.

    Raises:
        FileNotFoundError: si ninguna candidata existe.
    """
    candidates = _library_candidates(path)
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    searched = ", ".join(str(candidate) for candidate in candidates)
    raise FileNotFoundError(
        "no se encontro la biblioteca del C-ABI; compila con "
        f"`cargo build -p ruscadb-ffi` o define RUSCADB_FFI_LIB (probadas: {searched})"
    )


def load_library(path: str | os.PathLike[str] | None = None) -> ctypes.CDLL:
    """Carga la biblioteca del C-ABI y enlaza sus firmas.

    Args:
        path: Ruta explicita de la biblioteca; si es None se busca en
            ``RUSCADB_FFI_LIB`` y en ``target/{debug,release}``.

    Returns:
        La biblioteca cargada con ``argtypes``/``restype`` configurados.

    Raises:
        FileNotFoundError: si no se encuentra la biblioteca.
    """
    library = ctypes.CDLL(str(_locate_library(path)))

    library.ruscadb_open.argtypes = [c_char_p, c_uint32, _HANDLE_P]
    library.ruscadb_open.restype = c_int
    library.ruscadb_read_page.argtypes = [c_void_p, c_uint64, _U8P, c_size_t]
    library.ruscadb_read_page.restype = c_int
    library.ruscadb_write_page.argtypes = [c_void_p, c_uint64, _U8P, c_size_t]
    library.ruscadb_write_page.restype = c_int
    library.ruscadb_commit.argtypes = [c_void_p]
    library.ruscadb_commit.restype = c_int
    library.ruscadb_begin.argtypes = [c_void_p]
    library.ruscadb_begin.restype = c_int
    library.ruscadb_insert_batch.argtypes = [
        c_void_p,
        c_char_p,
        c_char_p,
        c_char_p,
        c_size_t,
    ]
    library.ruscadb_insert_batch.restype = c_int
    library.ruscadb_insert_batch_jsonl.argtypes = [
        c_void_p,
        c_char_p,
        c_char_p,
        c_char_p,
        c_size_t,
        c_size_t,
    ]
    library.ruscadb_insert_batch_jsonl.restype = c_int
    library.ruscadb_close.argtypes = [c_void_p]
    library.ruscadb_close.restype = c_int
    library.ruscadb_execute_len.argtypes = [c_void_p, c_char_p]
    library.ruscadb_execute_len.restype = c_size_t
    library.ruscadb_execute.argtypes = [c_void_p, c_char_p, c_char_p, c_size_t]
    library.ruscadb_execute.restype = c_int
    library.ruscadb_prepare.argtypes = [c_void_p, c_char_p, POINTER(c_uint64)]
    library.ruscadb_prepare.restype = c_int
    library.ruscadb_execute_prepared.argtypes = [
        c_void_p,
        c_uint64,
        c_char_p,
        c_char_p,
        c_size_t,
    ]
    library.ruscadb_execute_prepared.restype = c_int
    library.ruscadb_prepare_free.argtypes = [c_void_p, c_uint64]
    library.ruscadb_prepare_free.restype = c_int
    library.ruscadb_search_quantized.argtypes = [
        c_void_p,
        c_char_p,
        POINTER(ctypes.c_float),
        c_size_t,
        c_size_t,
        c_char_p,
        c_size_t,
    ]
    library.ruscadb_search_quantized.restype = c_int
    library.ruscadb_search_filtered.argtypes = [
        c_void_p,
        c_char_p,
        POINTER(ctypes.c_float),
        c_size_t,
        c_size_t,
        c_char_p,
        c_char_p,
        c_size_t,
    ]
    library.ruscadb_search_filtered.restype = c_int
    library.ruscadb_create_table.argtypes = [c_void_p, c_char_p, c_char_p]
    library.ruscadb_create_table.restype = c_int
    library.ruscadb_insert_record.argtypes = [c_void_p, c_char_p, c_char_p]
    library.ruscadb_insert_record.restype = c_int
    library.ruscadb_last_error.argtypes = [c_char_p, c_size_t]
    library.ruscadb_last_error.restype = c_size_t
    return library


def _lib() -> ctypes.CDLL:
    """Devuelve la biblioteca global, cargandola en el primer uso."""
    global _LIB
    if _LIB is None:
        _LIB = load_library()
    return _LIB


def last_error() -> str:
    """Devuelve el ultimo mensaje de error del hilo actual.

    Returns:
        El mensaje en UTF-8 (vacio si no hay error registrado).
    """
    library = _lib()
    length = int(library.ruscadb_last_error(None, 0))
    if length <= 0:
        return ""
    buffer = ctypes.create_string_buffer(length + 1)
    library.ruscadb_last_error(buffer, c_size_t(len(buffer)))
    return buffer.value.decode("utf-8", errors="replace")


def _check(code: int) -> None:
    """Convierte un codigo del ABI en excepcion si no es ``RC_OK``.

    Args:
        code: Codigo de retorno del ABI.

    Raises:
        RuscadbError: si ``code`` es distinto de ``RC_OK``.
    """
    if code != RC_OK:
        raise RuscadbError(code, last_error())


def open(  # noqa: A001 - nombre exigido por el contrato publico del wrapper
    data_path: str | os.PathLike[str], pool_capacity: int = 8
) -> c_void_p:
    """Abre (o crea) una base RuscaDB.

    Args:
        data_path: Ruta del archivo de paginas.
        pool_capacity: Numero de marcos del buffer pool (>= 1).

    Returns:
        El handle opaco devuelto por el ABI.

    Raises:
        RuscadbError: si el ABI devuelve un error.
    """
    handle = c_void_p()
    bytes_path = os.fsencode(os.fspath(data_path))
    _check(
        _lib().ruscadb_open(bytes_path, c_uint32(pool_capacity), ctypes.byref(handle))
    )
    return handle


def read_page(handle: c_void_p, page_id: int) -> bytes:
    """Lee una pagina completa (``PAGE_SIZE`` bytes).

    Args:
        handle: Handle devuelto por :func:`open`.
        page_id: Identificador de la pagina.

    Returns:
        El contenido de la pagina como ``bytes``.

    Raises:
        RuscadbError: si el ABI devuelve un error.
    """
    buffer = (ctypes.c_uint8 * PAGE_SIZE)()
    _check(
        _lib().ruscadb_read_page(
            handle, c_uint64(page_id), ctypes.cast(buffer, _U8P), c_size_t(PAGE_SIZE)
        )
    )
    return bytes(buffer)


def write_page(handle: c_void_p, page_id: int, data: bytes) -> None:
    """Escribe una pagina completa (``PAGE_SIZE`` bytes).

    Args:
        handle: Handle devuelto por :func:`open`.
        page_id: Identificador de la pagina.
        data: Contenido de exactamente ``PAGE_SIZE`` bytes.

    Raises:
        ValueError: si ``data`` no mide ``PAGE_SIZE`` bytes.
        RuscadbError: si el ABI devuelve un error.
    """
    payload = bytes(data)
    if len(payload) != PAGE_SIZE:
        raise ValueError(f"data debe medir PAGE_SIZE={PAGE_SIZE} bytes, no {len(payload)}")
    buffer = (ctypes.c_uint8 * PAGE_SIZE).from_buffer_copy(payload)
    _check(
        _lib().ruscadb_write_page(
            handle, c_uint64(page_id), ctypes.cast(buffer, _U8P), c_size_t(PAGE_SIZE)
        )
    )


def commit(handle: c_void_p) -> None:
    """Confirma los cambios pendientes (WAL-first + fsync).

    Args:
        handle: Handle devuelto por :func:`open`.

    Raises:
        RuscadbError: si el ABI devuelve un error.
    """
    _check(_lib().ruscadb_commit(handle))


def close(handle: c_void_p) -> None:
    """Cierra el handle y libera el motor.

    Args:
        handle: Handle devuelto por :func:`open`.

    Raises:
        RuscadbError: si el ABI devuelve un error.
    """
    _check(_lib().ruscadb_close(handle))


def execute(handle: c_void_p, sql: str) -> str:
    """Ejecuta una consulta RQL y devuelve el JSON de las filas.

    Esquema JSON: array de filas; cada fila es un objeto ``columna -> valor``
    y cada valor usa la forma externa de ``ScalarValue`` (por ejemplo
    ``{"Int": 1}`` o ``{"Text": "x"}``).

    Args:
        handle: Handle devuelto por :func:`open`.
        sql: Consulta RQL en texto UTF-8.

    Returns:
        El JSON serializado de las filas.

    Raises:
        RuscadbError: si la consulta o el handle fallan.
    """
    library = _lib()
    encoded = sql.encode("utf-8")
    length = int(library.ruscadb_execute_len(handle, encoded))
    if length <= 0:
        raise RuscadbError(RC_DOMAIN_ERROR, last_error())
    buffer = ctypes.create_string_buffer(length + 1)
    _check(library.ruscadb_execute(handle, encoded, buffer, c_size_t(len(buffer))))
    return buffer.value.decode("utf-8", errors="replace")


def prepare(handle: c_void_p, sql: str) -> int:
    """Prepara ``sql`` y devuelve un id opaco reutilizable.

    Args:
        handle: Handle devuelto por :func:`open`.
        sql: Consulta con marcadores ``?`` o ``$1..$n``.

    Returns:
        Id del statement en el cache del handle.

    Raises:
        RuscadbError: si el ABI rechaza la consulta.
    """
    stmt = c_uint64()
    _check(_lib().ruscadb_prepare(handle, sql.encode("utf-8"), ctypes.byref(stmt)))
    return int(stmt.value)


def execute_prepared(
    handle: c_void_p, stmt: int, params: list | None = None
) -> str:
    """Ejecuta un statement preparado con parámetros tipados.

    Args:
        handle: Handle devuelto por :func:`open`.
        stmt: Id devuelto por :func:`prepare`.
        params: Lista de valores; cada uno puede ser un escalar JSON o
            ``{"type": "int|float|text|bool|null", "value": ...}``.

    Returns:
        JSON de filas, igual que :func:`execute`.

    Raises:
        RuscadbError: si la aridad/tipo no cuadra o la ejecución falla.
    """
    payload = json.dumps(params or [], separators=(",", ":")).encode("utf-8")
    size = 1 << 16
    while True:
        buffer = ctypes.create_string_buffer(size)
        code = _lib().ruscadb_execute_prepared(
            handle, c_uint64(stmt), payload, buffer, c_size_t(size)
        )
        if code == RC_OK:
            return buffer.value.decode("utf-8", errors="replace")
        if code == RC_BUFFER_TOO_SMALL:
            size *= 2
            continue
        _check(code)


def prepare_free(handle: c_void_p, stmt: int) -> None:
    """Libera un statement preparado del cache del handle."""
    _check(_lib().ruscadb_prepare_free(handle, c_uint64(stmt)))


class PreparedStatement:
    """Statement preparado con ejecución tipada (SPEC-0211)."""

    def __init__(self, handle: c_void_p, sql: str) -> None:
        """Prepara ``sql`` en ``handle``."""
        self._handle = handle
        self._stmt = prepare(handle, sql)

    def execute(self, *params: object) -> str:
        """Ejecuta el statement con ``params`` en orden."""
        return execute_prepared(self._handle, self._stmt, list(params))

    def close(self) -> None:
        """Libera el statement (idempotente a nivel de usuario)."""
        if self._stmt:
            prepare_free(self._handle, self._stmt)
            self._stmt = 0

    def __enter__(self) -> "PreparedStatement":
        """Entra en el contexto del statement."""
        return self

    def __exit__(self, *_: object) -> None:
        """Libera el statement al salir del contexto."""
        self.close()


class Connection:
    """Handle con métodos orientados a objeto sobre el C-ABI."""

    def __init__(self, path: str | os.PathLike[str], pool_capacity: int = 8) -> None:
        """Abre la base y guarda el handle."""
        self.handle = open(path, pool_capacity)

    def execute(self, sql: str) -> str:
        """Ejecuta RQL y devuelve el JSON de filas."""
        return execute(self.handle, sql)

    def prepare(self, sql: str) -> PreparedStatement:
        """Prepara ``sql`` y devuelve un :class:`PreparedStatement`."""
        return PreparedStatement(self.handle, sql)

    def commit(self) -> None:
        """Confirma los cambios pendientes."""
        commit(self.handle)

    def close(self) -> None:
        """Cierra la base."""
        close(self.handle)

    def __enter__(self) -> "Connection":
        """Entra en el contexto de la conexión."""
        return self

    def __exit__(self, *_: object) -> None:
        """Cierra la conexión al salir del contexto."""
        self.close()


def search_quantized(
    handle: c_void_p, table: str, query: list[float], top_k: int = 5
) -> str:
    """KNN cuantizado (ANN + rescore) y devuelve el JSON de aciertos."""
    vector = (ctypes.c_float * len(query))(*query)
    buffer = ctypes.create_string_buffer(1 << 16)
    _check(
        _lib().ruscadb_search_quantized(
            handle,
            table.encode("utf-8"),
            vector,
            c_size_t(len(query)),
            c_size_t(top_k),
            buffer,
            c_size_t(len(buffer)),
        )
    )
    return buffer.value.decode("utf-8", errors="replace")


def search_filtered(
    handle: c_void_p,
    table: str,
    query: list[float],
    top_k: int,
    allowed: list[str],
) -> str:
    """KNN filtrado ACORN restringido a los ids permitidos."""
    vector = (ctypes.c_float * len(query))(*query)
    allowed_json = json.dumps(allowed).encode("utf-8")
    buffer = ctypes.create_string_buffer(1 << 16)
    _check(
        _lib().ruscadb_search_filtered(
            handle,
            table.encode("utf-8"),
            vector,
            c_size_t(len(query)),
            c_size_t(top_k),
            allowed_json,
            buffer,
            c_size_t(len(buffer)),
        )
    )
    return buffer.value.decode("utf-8", errors="replace")


def begin(handle: c_void_p) -> None:
    """Abre una transacción explícita (SPEC-0212)."""
    _check(_lib().ruscadb_begin(handle))


def insert_batch(
    handle: c_void_p, table: str, records: list[dict]
) -> list[str]:
    """Inserta un lote con una sola transacción y devuelve los ids."""
    payload = json.dumps(records, separators=(",", ":")).encode("utf-8")
    buffer = ctypes.create_string_buffer(4 << 20)
    _check(
        _lib().ruscadb_insert_batch(
            handle,
            table.encode("utf-8"),
            payload,
            buffer,
            c_size_t(len(buffer)),
        )
    )
    return json.loads(buffer.value.decode("utf-8", errors="replace"))


def insert_batch_jsonl(
    handle: c_void_p,
    table: str,
    path: str | os.PathLike[str],
    chunk_rows: int = 1024,
) -> list[str]:
    """Inserta un archivo JSONL en streaming (memoria O(chunk))."""
    buffer = ctypes.create_string_buffer(4 << 20)
    _check(
        _lib().ruscadb_insert_batch_jsonl(
            handle,
            table.encode("utf-8"),
            os.fsencode(os.fspath(path)),
            buffer,
            c_size_t(len(buffer)),
            c_size_t(chunk_rows),
        )
    )
    return json.loads(buffer.value.decode("utf-8", errors="replace"))


def create_table(handle: c_void_p, name: str, columns: list[dict[str, str]]) -> None:
    """Crea una tabla con columnas ``{"name","type"}``."""
    payload = json.dumps(columns, separators=(",", ":")).encode("utf-8")
    _check(_lib().ruscadb_create_table(handle, name.encode("utf-8"), payload))


@contextmanager
def open_database(path: str | os.PathLike[str], pool_capacity: int = 8):
    """Abre una base y garantiza ``close`` al salir del bloque ``with``.

    Args:
        path: Ruta del archivo de páginas.
        pool_capacity: Marcos del buffer pool.

    Yields:
        Handle opaco listo para :func:`execute`, :func:`create_table`, etc.
    """
    handle = open(path, pool_capacity)
    try:
        yield handle
    finally:
        close(handle)


def insert_record(handle: c_void_p, table: str, record: dict) -> None:
    """Inserta un registro ``{"scalars": {...}}``."""
    payload = json.dumps(record, separators=(",", ":")).encode("utf-8")
    _check(_lib().ruscadb_insert_record(handle, table.encode("utf-8"), payload))


__all__ = [
    "PAGE_SIZE",
    "RC_OK",
    "RC_NULL_POINTER",
    "RC_INVALID_HANDLE",
    "RC_DOMAIN_ERROR",
    "RC_PANIC",
    "RC_BUFFER_TOO_SMALL",
    "RuscadbError",
    "load_library",
    "last_error",
    "open",
    "open_database",
    "read_page",
    "write_page",
    "commit",
    "begin",
    "insert_batch",
    "insert_batch_jsonl",
    "close",
    "execute",
    "prepare",
    "execute_prepared",
    "prepare_free",
    "PreparedStatement",
    "Connection",
    "search_quantized",
    "search_filtered",
    "create_table",
    "insert_record",
]
