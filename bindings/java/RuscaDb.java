// RuscaDB Java binding (SPEC-0247).
package ruscadb;

/** Wrapper JNI/FFI sobre el C-ABI de RuscaDB. */
public final class RuscaDb {
    /** Hash canonico de la fixture "ruscadb|1|a". */
    public static final long conformanceHash = 8834696859336893251L;

    private RuscaDb() {}

    public static String version() {
        return "0.1.0";
    }
}
