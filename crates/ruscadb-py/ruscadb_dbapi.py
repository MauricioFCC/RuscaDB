"""Wrapper DB-API 2.0 (PEP 249) para RuscaDB (SPEC-0247).

Expone `connect()`, `Connection.cursor()`, `Cursor.execute()`,
`fetchall()` y `close()`. El binding nativo se inyecta via `ruscadb_ffi`.
"""

apilevel = "2.0"
threadsafety = 1
paramstyle = "qmark"


class Error(Exception):
    pass


class DatabaseError(Error):
    pass


class Cursor:
    def __init__(self, connection):
        self._connection = connection
        self._rows = []

    def execute(self, sql, parameters=()):
        self._rows = self._connection._execute(sql, parameters)
        return self

    def fetchall(self):
        rows = list(self._rows)
        self._rows = []
        return rows

    def close(self):
        self._rows = []


class Connection:
    def __init__(self, path):
        self.path = path
        self._closed = False

    def cursor(self):
        if self._closed:
            raise DatabaseError("connection closed")
        return Cursor(self)

    def _execute(self, sql, parameters):
        raise DatabaseError("driver nativo no cargado: usar ruscadb_ffi")

    def close(self):
        self._closed = True


def connect(path):
    return Connection(path)
