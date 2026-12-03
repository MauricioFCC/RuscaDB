// Persistencia del VFS WASI en IndexedDB.
// Cada entrada del PreopenDirectory("/tmp") es un fichero completo (data + wal +
// sidecars). Se guarda el Uint8Array tal cual; structured clone lo soporta.

const DB_NAME = "ruscadb-wasi";
const STORE = "files";
const VERSION = 1;

/**
 * Abre (o crea) la base IndexedDB.
 * @param {IDBFactory} [factory] Inyectable para tests.
 * @returns {Promise<IDBDatabase>}
 */
export function openDatabase(factory = globalThis.indexedDB) {
  if (!factory) {
    return Promise.reject(new Error("IndexedDB no está disponible en este entorno"));
  }
  return new Promise((resolve, reject) => {
    const request = factory.open(DB_NAME, VERSION);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(STORE)) {
        db.createObjectStore(STORE);
      }
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("IndexedDB open falló"));
  });
}

/**
 * Carga todos los ficheros persistidos.
 * @param {IDBFactory} [factory]
 * @returns {Promise<Map<string, Uint8Array>>}
 */
export async function loadFiles(factory = globalThis.indexedDB) {
  const db = await openDatabase(factory);
  return new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, "readonly");
    const store = tx.objectStore(STORE);
    const files = new Map();
    const request = store.openCursor();
    request.onsuccess = () => {
      const cursor = request.result;
      if (cursor) {
        const value = cursor.value;
        files.set(
          cursor.key,
          value instanceof Uint8Array ? value : new Uint8Array(value),
        );
        cursor.continue();
      } else {
        resolve(files);
      }
    };
    request.onerror = () => reject(request.error ?? new Error("IndexedDB load falló"));
  });
}

/**
 * Persiste el mapa de ficheros (nombre -> objeto con `.data`).
 * @param {Map<string, {data: Uint8Array}>} files
 * @param {IDBFactory} [factory]
 * @returns {Promise<void>}
 */
export async function saveFiles(files, factory = globalThis.indexedDB) {
  const db = await openDatabase(factory);
  return new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, "readwrite");
    const store = tx.objectStore(STORE);
    for (const [name, file] of files) {
      store.put(new Uint8Array(file.data), name);
    }
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error("IndexedDB save falló"));
    tx.onabort = () => reject(tx.error ?? new Error("IndexedDB save abortado"));
  });
}

/**
 * Borra la persistencia (reset de la base).
 * @param {IDBFactory} [factory]
 * @returns {Promise<void>}
 */
export async function clearFiles(factory = globalThis.indexedDB) {
  const db = await openDatabase(factory);
  return new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, "readwrite");
    tx.objectStore(STORE).clear();
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error("IndexedDB clear falló"));
  });
}
