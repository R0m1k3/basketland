//! Entretien : sauvegarde `VACUUM INTO` et purges (lot F).

use basketland_server::maintenance::{backup, prune_backups, purge, Purged, BACKUP_KEEP};
use basketland_server::schema::ensure_schema;
use chrono::{Duration, NaiveDate, TimeZone, Utc};
use rusqlite::Connection;

fn open() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;")
        .unwrap();
    (dir, c)
}

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
}

/// Sauvegarde pendant des écritures : la copie passe `integrity_check` et
/// contient les lignes validées avant la sauvegarde.
#[test]
fn sauvegarde_pendant_des_ecritures() {
    let (dir, c) = open();
    c.execute_batch("CREATE TABLE IF NOT EXISTS charge (n INTEGER, pad TEXT)")
        .unwrap();
    for i in 0..500 {
        c.execute("INSERT INTO charge VALUES (?1, zeroblob(2000))", [i])
            .unwrap();
    }
    let path = dir.path().join("basketland.db");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let w = Connection::open(path).unwrap();
            w.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
            let mut n = 1000;
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                w.execute("INSERT INTO charge VALUES (?1, zeroblob(2000))", [n])
                    .unwrap();
                n += 1;
            }
        })
    };
    let out = dir.path().join("backup");
    let f = backup(&c, &out, day(18)).unwrap().expect("créée");
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    writer.join().unwrap();
    assert_eq!(f.file_name().unwrap(), "basketland-2026-12-18.db");
    let b = Connection::open(&f).unwrap();
    let ok: String = b
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
    let n: i64 = b
        .query_row("SELECT COUNT(*) FROM charge", [], |r| r.get(0))
        .unwrap();
    assert!(n >= 500, "{n}");
    // Une seule fois par jour, aucun reste `.part`.
    assert!(backup(&c, &out, day(18)).unwrap().is_none());
    assert!(std::fs::read_dir(&out).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .ends_with(".part")));
}

/// 7 jours conservés, les plus anciens supprimés ; les autres fichiers du dossier restent.
#[test]
fn sept_sauvegardes_gardees() {
    let (dir, c) = open();
    let out = dir.path().join("backup");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("notes.txt"), b"x").unwrap();
    std::fs::write(out.join("basketland-2026-12-01.db.part"), b"x").unwrap();
    for d in 1..=10 {
        backup(&c, &out, day(d)).unwrap().unwrap();
    }
    let mut names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names.len(), BACKUP_KEEP + 1);
    assert_eq!(names[0], "basketland-2026-12-04.db");
    assert_eq!(names[BACKUP_KEEP - 1], "basketland-2026-12-10.db");
    assert!(names.contains(&"notes.txt".to_string()));
    assert_eq!(prune_backups(&out, BACKUP_KEEP), 0);
}

/// R11/O4 : journal et caches reconstructibles bornés ; états durables intacts.
#[test]
fn purge_bornee() {
    let (_dir, c) = open();
    let now = Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap();
    let iso = |d: i64| basketland_server::time::iso_utc(now - Duration::days(d));
    for d in [1, 29, 31, 90, 400] {
        c.execute(
            "INSERT INTO ingest_log (task, started_at) VALUES ('t', ?1)",
            [iso(d)],
        )
        .unwrap();
    }
    for (k, d) in [
        ("scoreboard:a", 5),
        ("scoreboard:b", 45),
        ("espn-roster:LAL", 60),
        ("analysis:1", 400),
        ("commentary:1", 400),
        ("okru-deleted:x", 400),
    ] {
        c.execute(
            "INSERT INTO kv_cache (key, value, updated_at) VALUES (?1, '{}', ?2)",
            rusqlite::params![k, iso(d)],
        )
        .unwrap();
    }
    assert_eq!(
        purge(&c, now).unwrap(),
        Purged {
            ingest_log: 3,
            kv_cache: 2
        }
    );
    assert_eq!(purge(&c, now).unwrap(), Purged::default());
    let n = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(n("SELECT COUNT(*) FROM ingest_log"), 2);
    assert_eq!(n("SELECT COUNT(*) FROM kv_cache"), 4);
}
