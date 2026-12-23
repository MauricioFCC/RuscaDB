// API principal-thread para RuscaDB en navegador.
// Mantiene el reactor WASI en un Worker y serializa las operaciones.

export class RuscaDB {
  #worker;
  #pending = new Map();
  #next = 1;

  constructor(worker) {
    this.#worker = worker;
    worker.onmessage = (event) => {
      const { id, result } = event.data;
      const pending = this.#pending.get(id);
      if (!pending) return;
      this.#pending.delete(id);
      if (result?.ok) pending.resolve(result);
      else pending.reject(new Error(result?.error?.message ?? "RuscaDB error"));
    };
    worker.onerror = (event) => {
      for (const pending of this.#pending.values()) {
        pending.reject(new Error(event.message ?? "worker error"));
      }
      this.#pending.clear();
    };
  }

  /**
   * Abre la base persistida en IndexedDB.
   * @param {{wasmUrl: string}} options
   * @returns {Promise<RuscaDB>}
   */
  static async open({ wasmUrl }) {
    const worker = new Worker(new URL("./ruscadb-worker.js", import.meta.url), {
      type: "module",
    });
    const db = new RuscaDB(worker);
    await db.#rpc({ op: "init" }, wasmUrl);
    return db;
  }

  /** Crea una tabla con columnas `{name,type:"int"|"float"|"text"|"bool"}`. */
  createTable(name, columns) {
    return this.#rpc({ op: "create_table", name, columns });
  }

  /** Prepara SQL con `$1..$n` o `?`. */
  prepare(sql) {
    return this.#rpc({ op: "prepare", sql });
  }

  /** Ejecuta un statement preparado con params tipados/escalares. */
  execute(statement, params = []) {
    return this.#rpc({ op: "execute", statement, params });
  }

  /** Cierra un statement. */
  closeStatement(statement) {
    return this.#rpc({ op: "close_statement", statement });
  }

  /** Cierra la sesión y termina el worker. */
  async close() {
    try {
      await this.#rpc({ op: "close_session" });
    } finally {
      this.#worker.terminate();
    }
  }

  #rpc(command, wasmUrl) {
    const id = this.#next++;
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { resolve, reject });
      this.#worker.postMessage({ id, wasmUrl, command });
    });
  }
}
