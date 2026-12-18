//! Lot E « données justes » côté ESPN : remplacements jamais vides et en une
//! transaction (B5), essais des stats plafonnés et bornés à la saison
//! (B4/O5), erreurs isolées par évènement (R13). Base au schéma réel
//! (`ensure_schema`), faux ESPN local (`BL_ESPN_SITE`) : aucune requête
//! vers le vrai site.

use axum::extract::{Query, State};
use basketland_server::db::Db;
use basketland_server::espn_events::{parse_scoreboard, parse_summary, ParsedSummary};
use basketland_server::ingest::{store_match_details, sync_stats_at};
use basketland_server::ingest_db::{upsert_matches, STATS_MAX_ATTEMPTS};
use basketland_server::schema::ensure_schema;
use chrono::{Duration, Utc};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const ID: i64 = 401909880;

fn raw(name: &str) -> Value {
    let path = format!("{}/../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn summary() -> ParsedSummary {
    parse_summary(&raw("espn-summary-401909880.json"), ID as f64, "nba")
}

struct Base {
    _dir: tempfile::TempDir,
    db: Db,
}

fn base() -> Base {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("basketland.db");
    ensure_schema(&path).unwrap();
    Base {
        db: Db::new(path),
        _dir: dir,
    }
}

fn insert(b: &Base, id: i64, season: i64, date: chrono::DateTime<Utc>) {
    b.db.with(|c| {
        c.execute(
            "INSERT INTO matches (id, espn_id, season, season_type, date_utc, home_abbr, home_name, away_abbr, away_name, status, created_at, updated_at)
             VALUES (?1, ?1, ?2, 'regular', ?3, 'LAL', 'Los Angeles Lakers', 'POR', 'Portland Trail Blazers', 'final', 'x', 'x')",
            rusqlite::params![id, season, basketland_server::time::iso_utc(date)],
        )
    })
    .unwrap();
}

fn count(c: &Connection, table: &str) -> i64 {
    c.query_row(
        &format!("SELECT COUNT(*) FROM {table} WHERE match_id = {ID}"),
        [],
        |r| r.get(0),
    )
    .unwrap()
}

fn counts(b: &Base) -> [i64; 5] {
    b.db.with(|c| {
        Ok([
            count(c, "team_stats"),
            count(c, "player_stats"),
            count(c, "match_leaders"),
            count(c, "plays"),
            count(c, "subtitles"),
        ])
    })
    .unwrap()
}

/// B5 : base remplie, fiche ESPN vide : rien n'est remplacé. Panne injectée
/// pendant l'écriture : retour arrière complet (match, stats, actions).
#[test]
fn b5_jamais_remplace_par_du_vide_et_tout_ou_rien() {
    let b = base();
    insert(&b, ID, 2026, Utc::now() - Duration::days(1));
    let m =
        b.db.with(|c| basketland_server::db::get_match(c, ID))
            .unwrap()
            .unwrap();
    let s = summary();
    b.db.with(|c| store_match_details(c, &m, &s))
        .unwrap()
        .unwrap();
    let full = counts(&b);
    assert!(full.iter().all(|n| *n > 0), "{full:?}");

    let empty = ParsedSummary {
        match_id: ID as f64,
        game: None,
        teams: vec![],
        players: vec![],
        leaders: vec![],
        plays: vec![],
    };
    b.db.with(|c| store_match_details(c, &m, &empty))
        .unwrap()
        .unwrap();
    assert_eq!(counts(&b), full);

    // Panne à l'écriture des actions : le match et les stats ne bougent pas non plus.
    let before: (String, String) = b
        .db
        .with(|c| {
            c.query_row(
                "SELECT (SELECT group_concat(stats_json) FROM team_stats WHERE match_id = ?1), status_detail FROM matches WHERE id = ?1",
                [ID],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .unwrap();
    b.db.with(|c| {
        c.execute_batch(
            "CREATE TRIGGER panne BEFORE INSERT ON plays BEGIN SELECT RAISE(ABORT, 'panne injectée'); END;",
        )
    })
    .unwrap();
    let mut changed = summary();
    changed.teams.truncate(1);
    if let Some(g) = changed.game.as_mut() {
        g.status_detail = "modifié".into();
    }
    let e =
        b.db.with(|c| store_match_details(c, &m, &changed))
            .unwrap_err();
    assert!(e.contains("panne injectée"), "{e}");
    assert_eq!(counts(&b), full);
    let after: (String, String) = b
        .db
        .with(|c| {
            c.query_row(
                "SELECT (SELECT group_concat(stats_json) FROM team_stats WHERE match_id = ?1), status_detail FROM matches WHERE id = ?1",
                [ID],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .unwrap();
    assert_eq!(after, before);
    // La connexion reste utilisable (pas de transaction restée ouverte).
    assert!(b.db.with(|c| Ok(c.is_autocommit())).unwrap());
}

/// R13 : un évènement ESPN impossible à écrire n'annule pas les autres.
#[test]
fn r13_un_evenement_corrompu_les_autres_ecrits() {
    let b = base();
    let list = parse_scoreboard(&raw("espn-scoreboard-20261027.json"), "nba");
    assert!(list.len() >= 3);
    // Un match déjà en base sous un autre id porte l'espn_id du 2e : conflit UNIQUE.
    b.db.with(|c| {
        c.execute(
            "INSERT INTO matches (id, espn_id, season, season_type, date_utc, home_abbr, home_name, away_abbr, away_name, status, created_at, updated_at)
             VALUES (1, ?1, 2026, 'regular', 'd', 'H', 'Home', 'A', 'Away', 'final', 'x', 'x')",
            [&list[1].espn_id],
        )
    })
    .unwrap();
    let n = b.db.with(|c| upsert_matches(c, &list)).unwrap();
    assert_eq!(n, list.len() - 1);
    let written: i64 =
        b.db.with(|c| {
            c.query_row("SELECT COUNT(*) FROM matches WHERE id <> 1", [], |r| {
                r.get(0)
            })
        })
        .unwrap();
    assert_eq!(written as usize, list.len() - 1);
}

// ------------------------------------------------------------------ B4/O5 : essais des stats

#[derive(Default)]
struct Espn {
    calls: Mutex<HashMap<String, usize>>,
}

async fn espn(
    State(e): State<Arc<Espn>>,
    Query(q): Query<HashMap<String, String>>,
) -> axum::Json<Value> {
    let ev = q.get("event").cloned().unwrap_or_default();
    *e.calls.lock().unwrap().entry(ev.clone()).or_default() += 1;
    // Fiche complète pour le vieux match, vide (pas encore publiée) pour les autres.
    axum::Json(if ev == ID.to_string() {
        raw("espn-summary-401909880.json")
    } else {
        Value::Object(Default::default())
    })
}

/// B4/O5 : 20 passages du job. Les matchs récents dont la fiche reste vide
/// sont essayés 10 fois au plus, avec un délai croissant pendant lequel le
/// match plus ancien est traité ; un match d'une autre saison n'est jamais
/// demandé.
#[tokio::test]
async fn b4_essais_plafonnes_et_matchs_anciens_traites() {
    let e = Arc::new(Espn::default());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    let app = axum::Router::new()
        .route("/nba/summary", axum::routing::get(espn))
        .with_state(e.clone());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    std::env::set_var("BL_ESPN_SITE", format!("http://{addr}"));

    let b = base();
    let now = Utc::now();
    insert(&b, 1, 2026, now - Duration::days(1));
    insert(&b, 2, 2026, now - Duration::days(2));
    insert(&b, ID, 2026, now - Duration::days(3));
    insert(&b, 3, 2025, now - Duration::days(200));
    let calls = |id: &str| e.calls.lock().unwrap().get(id).copied().unwrap_or(0);

    // 1er passage : les deux plus récents (limite 2), fiches vides.
    let r = sync_stats_at(&b.db, 2, 2026, now).await;
    assert!(r.ok, "{}", r.detail);
    assert_eq!((calls("1"), calls("2"), calls(&ID.to_string())), (1, 1, 0));
    // Une minute plus tard : ils attendent leur délai, le plus ancien passe.
    sync_stats_at(&b.db, 2, 2026, now + Duration::minutes(1)).await;
    assert_eq!((calls("1"), calls("2"), calls(&ID.to_string())), (1, 1, 1));
    let synced: bool =
        b.db.with(|c| {
            c.query_row(
                "SELECT stats_synced_at IS NOT NULL FROM matches WHERE id = ?1",
                [ID],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert!(synced);

    // 20 passages, deux jours d'écart (tout délai écoulé) : plafond atteint.
    for k in 1..=20 {
        sync_stats_at(&b.db, 2, 2026, now + Duration::days(2 * k)).await;
    }
    let max = STATS_MAX_ATTEMPTS as usize;
    assert_eq!((calls("1"), calls("2")), (max, max));
    assert_eq!(calls(&ID.to_string()), 1);
    assert_eq!(calls("3"), 0);
    let (attempts, next): (i64, String) =
        b.db.with(|c| {
            c.query_row(
                "SELECT stats_attempts, stats_next_at FROM matches WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
        .unwrap();
    assert_eq!(attempts, STATS_MAX_ATTEMPTS);
    assert!(next > basketland_server::time::iso_utc(now));
}

/// Délai entre deux essais : 15 min, doublé à chaque essai, au plus 24 h.
#[test]
fn b4_delai_croissant() {
    use basketland_server::ingest_db::stats_retry_delay_ms as d;
    assert_eq!(d(1), 15 * 60_000);
    assert_eq!(d(2), 30 * 60_000);
    assert_eq!(d(3), 60 * 60_000);
    assert_eq!(d(8), 24 * 3_600_000);
    assert_eq!(d(50), 24 * 3_600_000);
}
