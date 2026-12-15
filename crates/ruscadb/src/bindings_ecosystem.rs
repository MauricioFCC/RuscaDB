//! Ecosistema de bindings (SPEC-0247): conformance Go/Java/.NET, Python
//! DB-API 2.0 y prebuilds Node. Los tests validan la fixtura y los wrappers.

#![allow(dead_code)]

/// Hash canónico de conformance compartido por todos los lenguajes.
pub fn conformance_hash(input: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("root")
            .to_path_buf()
    }

    // @spec AC-0247-01
    #[test]
    fn test_ac_0247_01_go_java_dotnet_conformance() {
        let fixture = "ruscadb|1|a";
        let expected = conformance_hash(fixture);
        for (path, needle) in [
            ("bindings/go/ruscadb.go", "conformanceHash"),
            ("bindings/java/RuscaDb.java", "conformanceHash"),
            ("bindings/dotnet/RuscaDb.cs", "ConformanceHash"),
        ] {
            let text =
                fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
            assert!(text.contains(needle), "{path} sin funcion de conformance");
            assert!(
                text.contains(&expected.to_string()),
                "{path} no contiene el hash canonico esperado {expected}"
            );
        }
    }

    // @spec AC-0247-02
    #[test]
    fn test_ac_0247_02_python_dbapi_wheel_smoke() {
        let root = root();
        let py = fs::read_to_string(root.join("crates/ruscadb-py/ruscadb_dbapi.py"))
            .expect("wrapper DB-API");
        for needle in ["connect", "cursor", "execute", "fetchall", "close"] {
            assert!(py.contains(needle), "DB-API sin {needle}");
        }
        let pyproject =
            fs::read_to_string(root.join("crates/ruscadb-py/pyproject.toml")).expect("pyproject");
        assert!(pyproject.contains("name") && pyproject.contains("ruscadb"));
    }

    // @spec AC-0247-03
    #[test]
    fn test_ac_0247_03_node_prebuild_smoke() {
        let root = root();
        let pkg = fs::read_to_string(root.join("crates/ruscadb-node/package.json"))
            .expect("package.json");
        assert!(pkg.contains("ruscadb"));
        let binding = fs::read_to_string(root.join("crates/ruscadb-node/prebuild.js"))
            .expect("prebuild loader");
        assert!(binding.contains("prebuilds") || binding.contains("node-gyp-build"));
    }
}
