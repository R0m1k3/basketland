//! Garde-fou de l'espace disque (comme [`super::mem_guard`] pour la mémoire).
//!
//! Un travail média (extraction du son, pistes en cours) écrit dans le dossier
//! de données : sur un disque presque plein il échouait en plein travail,
//! laissait des fichiers tronqués puis réessayait en boucle. Avant de
//! démarrer, [`check`] vérifie l'espace libre du volume ; un disque plein est
//! classé comme une panne de service (reprise espacée, jamais décomptée dans
//! l'abandon du match) avec un message qui nomme le disque. `DISK_MIN_FREE_MB`
//! règle le seuil (1024 Mo par défaut, 0 : pas de contrôle).

use std::path::Path;

/// Seuil par défaut : de quoi extraire le son d'un match (≈ 100 Mo) et finir un travail.
const DEFAULT_MIN_FREE_MB: u64 = 1024;

/// Espace libre (pour un utilisateur non root), en Mo, du volume qui porte
/// `path` ou son plus proche dossier existant ; `None` si illisible.
pub fn free_mb(path: &Path) -> Option<u64> {
    let mut p = path;
    while !p.exists() {
        p = p.parent()?;
    }
    let c = std::ffi::CString::new(p.to_str()?).ok()?;
    // SAFETY: `statvfs` écrit dans une structure que nous possédons ; `c` est une chaîne C valide.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    Some((s.f_bavail as u64).saturating_mul(s.f_frsize as u64) / (1024 * 1024))
}

/// Seuil d'espace libre, en Mo.
pub fn min_free_mb() -> u64 {
    std::env::var("DISK_MIN_FREE_MB")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(DEFAULT_MIN_FREE_MB)
}

/// `Err(message)` si le volume de `dir` a moins de `need_mb` Mo libres
/// (`need_mb` = 0 : jamais).
pub fn check_free(dir: &Path, need_mb: u64) -> Result<(), String> {
    if need_mb == 0 {
        return Ok(());
    }
    match free_mb(dir) {
        Some(free) if free < need_mb => Err(format!(
            "disque presque plein : {free} Mo libres dans {} (il en faut {need_mb})",
            dir.display()
        )),
        _ => Ok(()),
    }
}

/// [`check_free`] avec le seuil réglé, avant un travail média.
pub fn check(dir: &Path) -> Result<(), String> {
    check_free(dir, min_free_mb())
}

/// Le texte d'une erreur dit-il que le disque est plein (ENOSPC, quota) ?
pub fn is_disk_full(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("no space left")
        || t.contains("disk quota exceeded")
        || t.contains("disque presque plein")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn espace_libre_lu_et_seuil_applique() {
        let dir = tempfile::tempdir().unwrap();
        let free = free_mb(dir.path()).expect("statvfs");
        assert!(free > 0);
        // Dossier pas encore créé : le volume du parent compte.
        assert_eq!(free_mb(&dir.path().join("a").join("b")), Some(free));
        assert!(check_free(dir.path(), 1).is_ok());
        assert!(check_free(dir.path(), 0).is_ok());
        let e = check_free(dir.path(), free + 1_000_000).unwrap_err();
        assert!(e.starts_with("disque presque plein"), "{e}");
        assert!(is_disk_full(&e));
        assert!(is_disk_full("write: No space left on device (os error 28)"));
        assert!(!is_disk_full("délai dépassé"));
    }
}
