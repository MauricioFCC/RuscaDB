//! ATTACH read-only y branching persistente fork/merge/rebase (SPEC-0252).

use std::collections::{BTreeMap, BTreeSet};

/// Fuente de solo lectura adjuntada con `ATTACH ... READ ONLY`.
#[derive(Debug, Clone)]
pub struct ReadOnlySource {
    rows: BTreeMap<i64, String>,
}

impl ReadOnlySource {
    /// Crea una fuente desde filas.
    pub fn new(rows: BTreeMap<i64, String>) -> Self {
        Self { rows }
    }

    /// `SELECT *` sobre la fuente.
    pub fn select(&self) -> Vec<(i64, String)> {
        self.rows.iter().map(|(k, v)| (*k, v.clone())).collect()
    }

    /// `SELECT * WHERE key = ?`.
    pub fn get(&self, key: i64) -> Option<&str> {
        self.rows.get(&key).map(String::as_str)
    }

    /// Cualquier DML falla con error tipado de solo lectura.
    pub fn insert(&self, _key: i64, _value: &str) -> Result<(), String> {
        Err("ATTACH READ ONLY: escritura rechazada".to_string())
    }
}

/// Conflicto de merge con las claves en disputa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeConflict {
    /// Claves modificadas en ambos lados.
    pub keys: Vec<i64>,
}

/// Rama con snapshot base y cambios propios.
#[derive(Debug, Clone)]
struct Branch {
    base: BTreeMap<i64, Option<String>>,
    changes: BTreeMap<i64, Option<String>>,
}

/// Gestor de branching persistente sobre un mapa clave->valor.
#[derive(Debug, Default)]
pub struct BranchManager {
    main: BTreeMap<i64, String>,
    branches: BTreeMap<String, Branch>,
}

impl BranchManager {
    /// Crea un gestor vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Estado actual de main.
    pub fn main(&self) -> &BTreeMap<i64, String> {
        &self.main
    }

    /// Escribe directamente en main (simula commits concurrentes).
    pub fn write_main(&mut self, key: i64, value: &str) {
        self.main.insert(key, value.to_string());
    }

    /// Crea una rama desde el snapshot actual de main.
    pub fn fork(&mut self, name: &str) {
        let base: BTreeMap<i64, Option<String>> = self
            .main
            .iter()
            .map(|(key, value)| (*key, Some(value.clone())))
            .collect();
        self.branches.insert(
            name.to_string(),
            Branch {
                base,
                changes: BTreeMap::new(),
            },
        );
    }

    /// Escribe en una rama (no afecta a main hasta merge).
    pub fn write_branch(&mut self, name: &str, key: i64, value: &str) -> Result<(), String> {
        let branch = self
            .branches
            .get_mut(name)
            .ok_or_else(|| format!("rama inexistente '{name}'"))?;
        branch.changes.insert(key, Some(value.to_string()));
        Ok(())
    }

    /// Borra una clave en una rama.
    pub fn delete_branch(&mut self, name: &str, key: i64) -> Result<(), String> {
        let branch = self
            .branches
            .get_mut(name)
            .ok_or_else(|| format!("rama inexistente '{name}'"))?;
        branch.changes.insert(key, None);
        Ok(())
    }

    /// Fusiona una rama en main; detecta conflictos por clave sin mutar main.
    ///
    /// Errors:
    ///     [`MergeConflict`] si main y la rama modificaron la misma clave.
    pub fn merge(&mut self, name: &str) -> Result<usize, MergeConflict> {
        let Some(branch) = self.branches.get(name).cloned() else {
            return Err(MergeConflict { keys: Vec::new() });
        };
        let mut conflicts = Vec::new();
        for (key, branch_value) in &branch.changes {
            let base_value = branch.base.get(key).cloned().unwrap_or(None);
            let main_value = self.main.get(key).cloned();
            if main_value != base_value {
                conflicts.push(*key);
            }
            let _ = branch_value;
        }
        if !conflicts.is_empty() {
            conflicts.sort_unstable();
            return Err(MergeConflict { keys: conflicts });
        }
        let applied = branch.changes.len();
        for (key, value) in &branch.changes {
            match value {
                Some(value) => {
                    self.main.insert(*key, value.clone());
                }
                None => {
                    self.main.remove(key);
                }
            }
        }
        self.branches.remove(name);
        Ok(applied)
    }

    /// Rebase de rama: reaplica sus cambios sobre el main actual si no hay
    /// conflictos.
    pub fn rebase(&mut self, name: &str) -> Result<(), MergeConflict> {
        let Some(branch) = self.branches.get(name).cloned() else {
            return Err(MergeConflict { keys: Vec::new() });
        };
        let mut conflicts: Vec<i64> = branch
            .changes
            .keys()
            .copied()
            .filter(|key| {
                let base = branch.base.get(key).cloned().unwrap_or(None);
                self.main.get(key).cloned() != base
            })
            .collect();
        if !conflicts.is_empty() {
            conflicts.sort_unstable();
            return Err(MergeConflict { keys: conflicts });
        }
        let base: BTreeMap<i64, Option<String>> = self
            .main
            .iter()
            .map(|(key, value)| (*key, Some(value.clone())))
            .collect();
        if let Some(branch) = self.branches.get_mut(name) {
            branch.base = base;
        }
        Ok(())
    }

    /// Claves modificadas en una rama.
    pub fn branch_keys(&self, name: &str) -> BTreeSet<i64> {
        self.branches
            .get(name)
            .map(|branch| branch.changes.keys().copied().collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    // @spec AC-0252-01
    #[test]
    fn test_ac_0252_01_attach_readonly_query() {
        let mut rows = BTreeMap::new();
        rows.insert(1, "uno".to_string());
        rows.insert(2, "dos".to_string());
        let source = ReadOnlySource::new(rows);
        assert_eq!(source.select().len(), 2);
        assert_eq!(source.get(2), Some("dos"));
        let err = source.insert(3, "tres").expect_err("read only");
        assert!(err.contains("READ ONLY"), "{err}");
    }

    // @spec AC-0252-02
    #[test]
    fn test_ac_0252_02_branch_fork_merge_disjoint() {
        let mut manager = BranchManager::new();
        manager.write_main(1, "base1");
        manager.write_main(2, "base2");
        manager.fork("b1");
        manager.write_branch("b1", 1, "rama1").expect("write rama");
        manager.write_main(2, "main2");
        let applied = manager.merge("b1").expect("merge sin conflicto");
        assert_eq!(applied, 1);
        assert_eq!(manager.main().get(&1).map(String::as_str), Some("rama1"));
        assert_eq!(manager.main().get(&2).map(String::as_str), Some("main2"));
        assert!(
            manager.branch_keys("b1").is_empty(),
            "rama fusionada desaparece"
        );
    }

    // @spec AC-0252-03
    #[test]
    fn test_ac_0252_03_branch_merge_conflict() {
        let mut manager = BranchManager::new();
        manager.write_main(1, "base");
        manager.fork("b2");
        manager.write_branch("b2", 1, "branch").expect("write");
        manager.write_main(1, "main-change");
        let snapshot = manager.main().clone();
        let conflict = manager.merge("b2").expect_err("conflicto");
        assert_eq!(conflict.keys, vec![1]);
        assert_eq!(manager.main(), &snapshot, "main intacto ante conflicto");
        assert_eq!(manager.branch_keys("b2"), BTreeSet::from([1]));
    }
}
