//! Entretien quotidien de la base : sauvegarde `VACUUM INTO` (7 jours
//! gardés) et purge des tables qui grossissent sans limite (R11/O4).

use crate::db::Db;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// Sauvegardes gardées (une par jour).
pub const BACKUP_KEEP: usize = 7;
/// `ingest_log` : jours gardés.
pub const INGEST_LOG_DAYS: i64 = 30;
/// Caches (`scoreboard:*`, `espn-roster:*`) : jours gardés.
pub const KV_CACHE_DAYS: i64 = 30;

/// Dossier des sauvegardes : `BACKUP_DIR`, sinon `<données>/backup` (`/data/backup`).
pub fn backup_dir() -> PathBuf {
    match std::env::var("BACKUP_DIR") {
        Ok(d) if !d.is_empty() => d.into(),
        _ => crate::ingest::data_dir().join("backup"),
    }
}

/// `BACKUP_DAILY=0` : pas de sauvegarde automatique.
pub fn backup_enabled() -> bool {
    std::env::var("BACKUP_DAILY").ok().as_deref() != Some("0")
}

fn backup_name(day: NaiveDate) -> String {
    format!("basketland-{}.db", day.format("%Y-%m-%d"))
}

/// Date d'une sauvegarde d'après son nom (`basketland-AAAA-MM-JJ.db`).
fn backup_day(name: &str) -> Option<NaiveDate> {
    let d = name.strip_prefix("basketland-")?.strip_suffix(".db")?;
    NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()
}

/// Sauvegarde du jour `day` dans `dir` : copie cohérente prise pendant que le
/// serveur écrit (`VACUUM INTO`), contrôlée (`integrity_check`) puis publiée
/// d'un coup par renommage : jamais de sauvegarde à moitié écrite sous le
/// nom final. Les plus anciennes au-delà de [`BACKUP_KEEP`] sont supprimées.
/// Rend le fichier, ou `None` si celui du jour existe déjà.
pub fn backup(c: &Connection, dir: &Path, day: NaiveDate) -> Result<Option<PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("dossier {} : {e}", dir.display()))?;
    let target = dir.join(backup_name(day));
    if target.exists() {
        return Ok(None);
    }
    // Place pour la copie (≈ la taille de la base) avant de commencer.
    let db_mb = c
        .query_row(
            "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0) as u64
        / (1024 * 1024);
    // DISK_MIN_FREE_MB=0 : aucun contrôle d'espace (comme pour la traduction).
    if crate::media::disk_guard::min_free_mb() > 0 {
        crate::media::disk_guard::check_free(dir, db_mb * 2 + 64)?;
    }
    let part = dir.join(format!("{}.part", backup_name(day)));
    let _ = std::fs::remove_file(&part);
    let run = || -> Result<(), String> {
        c.execute("VACUUM INTO ?1", [part.to_string_lossy().as_ref()])
            .map_err(|e| format!("VACUUM INTO : {e}"))?;
        let copy = Connection::open(&part).map_err(|e| e.to_string())?;
        let check: String = copy
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if check != "ok" {
            return Err(format!("integrity_check : {check}"));
        }
        drop(copy);
        std::fs::rename(&part, &target).map_err(|e| e.to_string())
    };
    if let Err(e) = run() {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    prune_backups(dir, BACKUP_KEEP);
    Ok(Some(target))
}

/// Garde les `keep` sauvegardes les plus récentes ; efface aussi les `.part` abandonnés.
pub fn prune_backups(dir: &Path, keep: usize) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut days: Vec<(NaiveDate, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("basketland-") && name.ends_with(".db.part") {
            let _ = std::fs::remove_file(e.path());
        } else if let Some(d) = backup_day(&name) {
            days.push((d, e.path()));
        }
    }
    days.sort_by_key(|d| std::cmp::Reverse(d.0));
    days.iter()
        .skip(keep)
        .filter(|(_, p)| std::fs::remove_file(p).is_ok())
        .count()
}

/// Lignes supprimées par [`purge`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Purged {
    pub ingest_log: usize,
    pub kv_cache: usize,
}

/// Purge (R11/O4) : journal des jobs au-delà de 30 jours ; caches
/// reconstructibles (`scoreboard:*`, `espn-roster:*`) non rafraîchis depuis
/// 30 jours. Les états durables du `kv_cache` (pistes, analyses, listes
/// refusées…) ne sont jamais touchés.
pub fn purge(c: &Connection, now: DateTime<Utc>) -> rusqlite::Result<Purged> {
    let cut = |days| crate::time::iso_utc(now - Duration::days(days));
    crate::db::tx(c, || {
        let ingest_log = c.execute(
            "DELETE FROM ingest_log WHERE started_at < ?1",
            [cut(INGEST_LOG_DAYS)],
        )?;
        let kv_cache = c.execute(
            "DELETE FROM kv_cache WHERE (key LIKE 'scoreboard:%' OR key LIKE 'espn-roster:%') AND updated_at < ?1",
            [cut(KV_CACHE_DAYS)],
        )?;
        Ok(Purged {
            ingest_log,
            kv_cache,
        })
    })
}

/// Job quotidien : purge puis sauvegarde (connexion à part : une copie longue
/// ne bloque pas les requêtes).
pub async fn daily(db: &Db) {
    match db.run(|c| purge(c, Utc::now())).await {
        Ok(p) if p != Purged::default() => println!(
            "[entretien] purge : {} ligne(s) de journal, {} cache(s) périmé(s)",
            p.ingest_log, p.kv_cache
        ),
        Ok(_) => {}
        Err(e) => eprintln!("[entretien] purge impossible : {e}"),
    }
    if !backup_enabled() {
        return;
    }
    let dir = backup_dir();
    let day = Utc::now().date_naive();
    match db.run_own(move |c| Ok(backup(c, &dir, day))).await {
        Ok(Ok(Some(f))) => println!("[entretien] sauvegarde : {}", f.display()),
        Ok(Ok(None)) => {}
        Ok(Err(e)) | Err(e) => eprintln!("[entretien] sauvegarde impossible : {e}"),
    }
}
