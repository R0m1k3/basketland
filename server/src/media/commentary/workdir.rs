//! Dossier de travail d'une vidéo (`${dataDir()}/commentary/<okId>/`).

use crate::media::abort::{sleep, AbortSignal};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// `workDir` : `<données>/commentary/<okId>` (caractères hors `[\w-]` remplacés par `_`).
pub fn work_dir(ok_id: &str) -> PathBuf {
    let mut safe = String::with_capacity(ok_id.len());
    for c in ok_id.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            safe.push(c);
        } else {
            // Remplacement par unité UTF-16, comme `String.replace` de JavaScript.
            for _ in 0..c.len_utf16() {
                safe.push('_');
            }
        }
    }
    crate::media::local_ai::data_dir()
        .join("commentary")
        .join(safe)
}

pub(crate) fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `readJson` : contenu JSON d'un fichier, `None` s'il est absent ou illisible.
pub(crate) fn read_json(file: &Path) -> Option<Value> {
    let s = std::fs::read_to_string(file).ok()?;
    crate::jsval::js_parse(&s)
}

/// `writeJson` : écrit `<fichier>.part` puis renomme.
pub(crate) fn write_json(file: &Path, value: &Value) -> std::io::Result<()> {
    // Fichier temporaire propre à chaque écriture : deux écritures simultanées
    // du même fichier ne se volent pas leur `.part`.
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = PathBuf::from(format!("{}.{n}.part", file.display()));
    std::fs::write(&tmp, value.to_string())?;
    std::fs::rename(&tmp, file)
}

/// `pruneWorkDirs` : supprime les dossiers de travail non modifiés depuis
/// `max_age_ms` (10 jours par défaut), sauf ceux de `keep`. Rend leur nombre.
pub fn prune_work_dirs(max_age_ms: Option<f64>, keep: &[PathBuf]) -> usize {
    let max_age = max_age_ms.unwrap_or(10.0 * 24.0 * 3_600_000.0);
    let root = crate::media::local_ai::data_dir().join("commentary");
    let Ok(entries) = std::fs::read_dir(&root) else {
        return 0;
    };
    let mut n = 0;
    for e in entries.flatten() {
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let dir = root.join(e.file_name());
        if keep.contains(&dir) {
            continue;
        }
        let Ok(mtime) = std::fs::metadata(&dir).and_then(|m| m.modified()) else {
            continue; // dossier disparu entre-temps
        };
        let age = SystemTime::now()
            .duration_since(mtime)
            .map_or(0.0, |d| d.as_millis() as f64);
        if age > max_age && std::fs::remove_dir_all(&dir).is_ok() {
            n += 1;
        }
    }
    n
}

/// Attente sans signal (pause interrompue) réexportée pour `run`.
pub(crate) async fn pause(ms: f64, signal: &AbortSignal) {
    sleep(crate::js::max(0.0, ms) as u64, Some(signal)).await;
}
