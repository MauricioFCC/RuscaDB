//! Cadena de suministro y evidencia de seguridad externa (SPEC-0250).

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("root")
            .to_path_buf()
    }

    // @spec AC-0250-01
    #[test]
    fn test_ac_0250_01_signed_release_and_provenance() {
        let root = root();
        let release =
            fs::read_to_string(root.join(".github/workflows/release.yml")).expect("release.yml");
        for needle in ["cosign", "attest", "provenance", "sha256"] {
            assert!(
                release.to_ascii_lowercase().contains(needle),
                "release.yml sin {needle}"
            );
        }
        let verify = fs::read_to_string(root.join("scripts/verify_release_signatures.sh"))
            .expect("verify script");
        assert!(verify.contains("cosign verify-blob") || verify.contains("cosign verify"));
    }

    // @spec AC-0250-02
    #[test]
    fn test_ac_0250_02_scorecard_and_deps() {
        let root = root();
        let scorecard = fs::read_to_string(root.join(".github/workflows/scorecard.yml"))
            .expect("scorecard workflow");
        assert!(scorecard.contains("ossf/scorecard-action"));
        let dependabot =
            fs::read_to_string(root.join(".github/dependabot.yml")).expect("dependabot");
        assert!(dependabot.contains("cargo") && dependabot.contains("github-actions"));
        let fuzz = fs::read_to_string(root.join("docs/security/fuzzing.md"))
            .expect("fuzz doc")
            .to_ascii_lowercase();
        assert!(fuzz.contains("corpus") && fuzz.contains("parser"));
    }

    // @spec AC-0250-03
    #[test]
    fn test_ac_0250_03_external_audit_package() {
        let root = root();
        let audit =
            fs::read_to_string(root.join("docs/security/audit-package.md")).expect("audit package");
        let audit = audit.to_ascii_lowercase();
        for needle in ["kat", "commit", "hash", "ml-kem", "alcance"] {
            assert!(audit.contains(needle), "audit package sin {needle}");
        }
    }
}
