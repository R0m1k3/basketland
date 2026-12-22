//! Schéma et migrations de la base (étape 8b) : une base créée par Rust est
//! identique à celle que crée Node (texte des `CREATE` de `sqlite_master`,
//! relevé par les scripts de fixtures sur une base neuve de `db.ts`), et une
//! base ancienne reçoit les colonnes ajoutées depuis, comme `migrate`.

use basketland_server::commentary_db as cdb;
use basketland_server::schema::{
    ensure_schema, migrate, run_migrations, Migration, MIGRATIONS, SCHEMA_SQL, SCHEMA_VERSION,
    VIDEO_OK_ID_INDEX,
};
use rusqlite::Connection;
use serde_json::Value;

fn master(c: &Connection) -> Vec<String> {
    let mut st = c
        .prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Colonnes de `matches` ajoutées par `migrate` depuis le retrait de Node
/// (NBA Cup, diffusion en France, replay de repli, essais des stats) :
/// absentes des bases des fixtures.
const SINCE_NODE: &str = ", competition TEXT DEFAULT '', tv_fr TEXT DEFAULT '', video_provisional INTEGER NOT NULL DEFAULT 0, stats_attempts INTEGER NOT NULL DEFAULT 0, stats_next_at TEXT";

fn node_schema(fixture: &str) -> Vec<String> {
    let fx: Value = serde_json::from_str(fixture).unwrap();
    let mut out: Vec<String> = fx["schema"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let s = s.as_str().unwrap();
            if s.starts_with("CREATE TABLE matches (") {
                s.replace(
                    ", video_kind TEXT)",
                    &format!(", video_kind TEXT{SINCE_NODE})"),
                )
            } else if s.starts_with("CREATE TABLE commentary_cues (") {
                s.replace("speaker INTEGER,", "speaker INTEGER, speech_end_ts REAL,")
            } else if s.starts_with("CREATE TABLE sessions (") {
                // `label` (nom de l'appareil, connexion par code) : ajoutée depuis Node.
                s.replace(
                    "expires_at TEXT NOT NULL\n)",
                    "expires_at TEXT NOT NULL,\n  label TEXT\n)",
                )
            } else {
                s.to_string()
            }
        })
        .collect();
    // Tables du doublage (migration 2), absentes des bases de Node.
    let dub = Connection::open_in_memory().unwrap();
    dub.execute_batch(basketland_server::schema::DUB_SCHEMA_SQL)
        .unwrap();
    out.extend(master(&dub));
    // Index unique des replays (une vidéo ok.ru = un match), créé par `migrate`.
    out.push(VIDEO_OK_ID_INDEX.to_string());
    out
}

#[test]
fn base_neuve_identique_a_celle_de_node() {
    let dir = tempfile::tempdir().unwrap();
    // Dossier absent : créé, comme `fs.mkdirSync(..., { recursive: true })`.
    let file = dir
        .path()
        .join("sous")
        .join("dossier")
        .join("basketland.db");
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    let rust = master(&c);
    for fixture in [
        include_str!("fixtures/commentary.expected.json"),
        include_str!("fixtures/pages.expected.json"),
    ] {
        assert_eq!(rust, node_schema(fixture));
    }
    let mode: String = c
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    // Idempotent : une seconde ouverture ne change rien.
    drop(c);
    ensure_schema(&file).unwrap();
    assert_eq!(master(&Connection::open(&file).unwrap()), rust);
}

#[test]
fn ancienne_base_migree_comme_node() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    let c = Connection::open(&file).unwrap();
    // Base d'avant les migrations de colonnes (`SCHEMA_SQL` seul : ni
    // `video_kind`, ni `complete`…), avec une piste déjà écrite.
    c.execute_batch(SCHEMA_SQL).unwrap();
    c.execute_batch(
        "INSERT INTO matches (id, espn_id, season, season_type, date_utc, home_abbr, home_name, away_abbr, away_name, status, created_at, updated_at)
           VALUES (1, 'e1', 2026, 'regular', 'd', 'H', 'Home', 'A', 'Away', 'final', 'x', 'x');
         INSERT INTO commentary_tracks (match_id, ok_id, transcribe_model, translate_model, cues, created_at)
           VALUES (1, 'ok', 'w', 'l', 3, 'x');",
    )
    .unwrap();
    drop(c);
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    let cols = |t: &str| -> Vec<String> {
        let mut st = c.prepare(&format!("PRAGMA table_info({t})")).unwrap();
        st.query_map([], |r| r.get::<_, String>("name"))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert!(cols("matches").ends_with(&[
        "video_kind".to_string(),
        "competition".to_string(),
        "tv_fr".to_string(),
        "video_provisional".to_string(),
        "stats_attempts".to_string(),
        "stats_next_at".to_string()
    ]));
    assert!(cols("commentary_tracks").ends_with(&[
        "complete".to_string(),
        "chunk_sec".to_string(),
        "chunks_total".to_string()
    ]));
    assert!(cols("commentary_cues").contains(&"emphasis".to_string()));
    assert!(cols("commentary_cues").contains(&"speech_end_ts".to_string()));
    // Pistes antérieures, écrites d'un bloc : complètes.
    let complete: i64 = c
        .query_row(
            "SELECT complete FROM commentary_tracks WHERE match_id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(complete, 1);
    for t in ["users", "sessions", "settings", "ingest_log"] {
        assert!(!cols(t).is_empty(), "{t}");
    }
    // Rejouée : rien ne change (la piste reste complète, pas de colonne en double).
    let n = cols("commentary_tracks").len();
    let m = cols("matches").len();
    migrate(&c).unwrap();
    assert_eq!(cols("commentary_tracks").len(), n);
    assert_eq!(cols("matches").len(), m);
}

#[test]
fn dossier_non_inscriptible_message_explicite() {
    let dir = tempfile::tempdir().unwrap();
    // Un fichier à la place du dossier : création impossible, même message que Node.
    let blocker = dir.path().join("data");
    std::fs::write(&blocker, b"x").unwrap();
    let e = ensure_schema(&blocker.join("basketland.db")).unwrap_err();
    assert!(
        e.starts_with("Impossible de créer le répertoire de la base ("),
        "{e}"
    );
    assert!(
        e.ends_with("sur Unraid, chown -R 1000:1000 /mnt/user/appdata/basketland"),
        "{e}"
    );
}

/// B1 : une base de production avec des doublons de `video_ok_id` démarre ;
/// le match le plus fiable garde la vidéo (ancres manuelles ou OCR, sinon le
/// plus ancien), les autres repassent en recherche, puis l'index unique est
/// créé.
#[test]
fn doublons_de_replay_regles_avant_l_index_unique() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    let c = Connection::open(&file).unwrap();
    c.execute_batch(SCHEMA_SQL).unwrap();
    let ins = |id: i64, date: &str, ok: &str| {
        c.execute(
            "INSERT INTO matches (id, espn_id, season, season_type, date_utc, home_abbr, home_name, away_abbr, away_name, status,
               video_ok_id, video_available, video_duration, video_checked_at, created_at, updated_at)
             VALUES (?1, ?1, 2026, 'regular', ?2, 'LAC', 'LA Clippers', 'LAL', 'Los Angeles Lakers', 'final', ?3, 1, 8000, 'x', 'x', 'x')",
            rusqlite::params![id, date, ok],
        )
        .unwrap();
    };
    // Vidéo A : trois matchs ; le plus récent porte une ancre manuelle.
    ins(1, "2026-10-28T02:00:00.000Z", "A");
    ins(2, "2026-10-29T02:00:00.000Z", "A");
    ins(3, "2026-10-30T02:00:00.000Z", "A");
    // Vidéo B : deux matchs sans ancre (le plus ancien la garde).
    ins(4, "2026-11-02T02:00:00.000Z", "B");
    ins(5, "2026-11-01T02:00:00.000Z", "B");
    // Vidéo C : un seul match, intact.
    ins(6, "2026-11-03T02:00:00.000Z", "C");
    c.execute_batch(
        "INSERT INTO sync_anchors (match_id, period, clock_sec, video_ts, method) VALUES (3, 1, 600, 50, 'manual');
         INSERT INTO sync_anchors (match_id, period, clock_sec, video_ts, method) VALUES (1, 1, 600, 50, 'audio');
         INSERT INTO commentary_tracks (match_id, ok_id, transcribe_model, translate_model, created_at) VALUES (1, 'A', 'w', 't', 'x');",
    )
    .unwrap();
    drop(c);
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    let videos: Vec<(i64, Option<String>, i64, Option<String>)> = {
        let mut st = c
            .prepare("SELECT id, video_ok_id, video_available, video_checked_at FROM matches ORDER BY id")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        videos,
        vec![
            (1, None, 0, None),
            (2, None, 0, None),
            (3, Some("A".into()), 1, Some("x".into())),
            (4, None, 0, None),
            (5, Some("B".into()), 1, Some("x".into())),
            (6, Some("C".into()), 1, Some("x".into())),
        ]
    );
    // Données des matchs remis en recherche effacées ; l'ancre gardée reste.
    let n = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(n("SELECT COUNT(*) FROM sync_anchors WHERE match_id = 1"), 0);
    assert_eq!(n("SELECT COUNT(*) FROM commentary_tracks"), 0);
    assert_eq!(n("SELECT COUNT(*) FROM sync_anchors WHERE match_id = 3"), 1);
    // Index en place : un doublon est refusé.
    assert!(c
        .execute("UPDATE matches SET video_ok_id = 'C' WHERE id = 4", [])
        .is_err());
}

fn user_version(c: &Connection) -> i64 {
    c.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

fn base_v2_avec_sous_titre(file: &std::path::Path) -> Connection {
    let c = Connection::open(file).unwrap();
    run_migrations(&c, &MIGRATIONS[..2]).unwrap();
    assert_eq!(user_version(&c), 2);
    c.execute_batch(
        "INSERT INTO matches (id, espn_id, season, season_type, date_utc, home_abbr, home_name, away_abbr, away_name, status, created_at, updated_at)
           VALUES (1, 'e1', 2026, 'regular', 'd', 'H', 'Home', 'A', 'Away', 'final', 'x', 'x');
         INSERT INTO commentary_chunks (match_id, idx, keep_from, keep_to) VALUES (1, 0, 0, 60);
         INSERT INTO commentary_cues (match_id, seq, start_ts, end_ts, text_en, text_fr, speaker)
           VALUES (1, 100001, 4, 5.2, 'The ball.', 'Le ballon.', 1);",
    ).unwrap();
    c
}

#[test]
fn traduction_apres_mise_a_jour_d_une_base_v2() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    drop(base_v2_avec_sous_titre(&file));

    // Même chemin que le démarrage du serveur, puis publication du tronçon suivant.
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    let track = cdb::CommentaryTrackMeta {
        ok_id: "ok".into(),
        transcribe_model: "w".into(),
        translate_model: "m".into(),
        chunk_sec: Some(60.0),
        chunks_total: Some(2.0),
    };
    let chunk = cdb::PublishedChunk {
        idx: 1,
        keep_from: 60.0,
        keep_to: 120.0,
    };
    let cue = cdb::CueInput {
        seq: cdb::chunk_seq_base(1) + 1,
        start_ts: 64.0,
        end_ts: 65.2,
        speech_end_ts: 64.6,
        text_en: "He scores!".into(),
        text_fr: "Il marque !".into(),
        untranslated: false,
        emphasis: 2.0,
        speaker: Some(0),
    };
    let publication = cdb::publish_commentary_chunk(&c, 1, &track, chunk, &[cue]).unwrap();
    assert_eq!(publication, (2, true));
    assert_eq!(user_version(&c), SCHEMA_VERSION);
    let rows = cdb::get_commentary_cues(&c, 1).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].text_fr, "Le ballon.");
    assert_eq!(rows[0].speaker, Some(1));
    assert_eq!(rows[0].speech_end_ts, None);
    assert_eq!(rows[1].speech_end_ts, Some(64.6));
    assert_eq!(rows[1].end_ts, 65.2);
}

#[test]
fn seul_l_echec_speech_end_ts_est_retire_du_cache() {
    use basketland_server::db::{kv_get, kv_set};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    let c = base_v2_avec_sous_titre(&file);
    let reason = "Traduction des commentaires impossible : table commentary_cues has no column named speech_end_ts";
    let failed = json!({"ok": false, "reason": reason, "failures": 4});
    kv_set(&c, "commentary:1", &failed).unwrap();
    let keep = [
        (
            "commentary:2",
            json!({"ok": false, "reason": "autre erreur"}),
        ),
        ("commentary:3", json!({"ok": true, "reason": reason})),
        ("commentary:1:stats", failed.clone()),
        ("commentary-stopped:1", json!({"at": "2026-10-28"})),
        ("dub:1", failed),
    ];
    for (key, value) in &keep {
        kv_set(&c, key, value).unwrap();
    }
    // Une entrée illisible ne doit ni bloquer le démarrage ni annuler la reprise.
    c.execute_batch(
        "INSERT INTO kv_cache (key, value, updated_at) VALUES ('commentary:4', '{', 'x')",
    )
    .unwrap();
    drop(c);
    ensure_schema(&file).unwrap();
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    assert_eq!(kv_get(&c, "commentary:1", None).unwrap(), None);
    for (key, value) in keep {
        assert_eq!(kv_get(&c, key, None).unwrap(), Some(value), "{key}");
    }
    assert_eq!(
        cdb::get_commentary_cues(&c, 1).unwrap()[0].text_fr,
        "Le ballon."
    );
}

#[test]
fn base_v2_avec_fin_de_parole_deja_enregistree() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    let c = base_v2_avec_sous_titre(&file);
    // Installations neuves de la première image qui enregistrait la fin de parole.
    c.execute_batch(
        "ALTER TABLE commentary_cues ADD COLUMN speech_end_ts REAL;
         UPDATE commentary_cues SET speech_end_ts = 4.6;",
    )
    .unwrap();
    drop(c);
    ensure_schema(&file).unwrap();
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    assert_eq!(user_version(&c), SCHEMA_VERSION);
    let rows = cdb::get_commentary_cues(&c, 1).unwrap();
    assert_eq!(rows[0].speech_end_ts, Some(4.6));
}

/// R4 : une base neuve porte la version du schéma ; une base d'avant les
/// versions (0) est migrée puis numérotée ; rejouer ne change rien.
#[test]
fn version_du_schema_posee_au_demarrage() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    let c = Connection::open(&file).unwrap();
    c.execute_batch(SCHEMA_SQL).unwrap();
    assert_eq!(user_version(&c), 0);
    drop(c);
    ensure_schema(&file).unwrap();
    ensure_schema(&file).unwrap();
    assert_eq!(
        user_version(&Connection::open(&file).unwrap()),
        SCHEMA_VERSION
    );
}

/// R4 : chaque migration est une transaction. Une migration qui échoue (ou
/// panique) ne laisse ni demi-étape ni numéro de version avancé ; le
/// redémarrage reprend à l'étape en échec.
#[test]
fn migration_en_echec_annulee_puis_reprise() {
    let c = Connection::open_in_memory().unwrap();
    let a: Migration = |c| c.execute_batch("CREATE TABLE a (x)");
    let b_ko: Migration = |c| {
        c.execute_batch("CREATE TABLE b (x); INSERT INTO a VALUES (1);")?;
        c.execute_batch("SELECT * FROM table_inexistante")
    };
    let b_ok: Migration = |c| c.execute_batch("CREATE TABLE b (x); INSERT INTO a VALUES (1);");
    let b_panic: Migration = |c| {
        c.execute_batch("CREATE TABLE b (x)").unwrap();
        panic!("coupure entre deux étapes");
    };
    let e = run_migrations(&c, &[a, b_ko]).unwrap_err();
    assert!(e.contains("migration 2"), "{e}");
    assert_eq!(user_version(&c), 1);
    let tables = |c: &Connection| -> i64 {
        c.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('a','b')",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(tables(&c), 1);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_migrations(&c, &[a, b_panic])
    }));
    assert!(r.is_err());
    assert!(c.is_autocommit());
    assert_eq!((user_version(&c), tables(&c)), (1, 1));
    // Redémarrage avec la migration corrigée : schéma complet.
    run_migrations(&c, &[a, b_ok]).unwrap();
    assert_eq!((user_version(&c), tables(&c)), (2, 2));
    let n: i64 = c
        .query_row("SELECT COUNT(*) FROM a", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

/// R4 : base plus récente que le binaire (retour à une ancienne image) : refus.
#[test]
fn base_plus_recente_que_le_binaire_refusee() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    c.execute_batch(&format!("PRAGMA user_version = {}", SCHEMA_VERSION + 1))
        .unwrap();
    drop(c);
    let e = ensure_schema(&file).unwrap_err();
    assert!(e.contains("plus récente"), "{e}");
}

/// Fournisseur OpenAI retiré : le moteur « openai » devient « local », la clé
/// OpenAI est effacée, la clé MiniMax et la case MiniMax restent. Rejouable.
#[test]
fn reglages_openai_migres_sans_perdre_la_cle_minimax() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("basketland.db");
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    for (k, v) in [
        ("translate_engine", "openai"),
        ("openai_api_key", "sk-test-0123456789abcd"),
        ("openai_model", "gpt-5.4-mini"),
        ("minimax_api_key", "mm-key-0123456789abcdef"),
        ("minimax_translate", "0"),
        ("auto_translate", "1"),
    ] {
        c.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, 'x')",
            [k, v],
        )
        .unwrap();
    }
    drop(c);
    ensure_schema(&file).unwrap();
    ensure_schema(&file).unwrap();
    let c = Connection::open(&file).unwrap();
    let get = |k: &str| -> Option<String> {
        c.query_row("SELECT value FROM settings WHERE key = ?1", [k], |r| {
            r.get(0)
        })
        .ok()
    };
    assert_eq!(get("translate_engine").as_deref(), Some("local"));
    assert_eq!(get("openai_api_key"), None);
    assert_eq!(get("openai_model"), None);
    assert_eq!(
        get("minimax_api_key").as_deref(),
        Some("mm-key-0123456789abcdef")
    );
    assert_eq!(get("minimax_translate").as_deref(), Some("0"));
    assert_eq!(get("auto_translate").as_deref(), Some("1"));
}
