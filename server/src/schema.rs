//! Schéma de la base et migrations (équivalents de `openDatabase` et
//! `migrate` de `src/lib/db.ts`) : depuis l'étape 8b, c'est le serveur Rust
//! qui crée et met à jour la base au démarrage, avant de lancer Node. Mêmes
//! instructions SQL, au caractère près : `sqlite_master` garde le texte des
//! `CREATE`, une base créée par Rust est donc identique à une base créée par
//! Node (vérifié par `tests/schema.rs` contre les bases des fixtures).
//!
//! Garder ces textes en phase avec `SCHEMA_SQL` et `AUTH_SCHEMA_SQL` de
//! `db.ts` tant que Node les a encore.

use rusqlite::Connection;
use std::path::Path;

/// `SCHEMA_SQL` : matchs, stats, play-by-play, VF, calage, traduction, caches, journal.
pub const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS matches (
  id INTEGER PRIMARY KEY,
  espn_id TEXT UNIQUE NOT NULL,
  league TEXT NOT NULL DEFAULT 'nba',
  season INTEGER NOT NULL,
  season_type TEXT NOT NULL,
  date_utc TEXT NOT NULL,
  home_abbr TEXT NOT NULL,
  home_name TEXT NOT NULL,
  away_abbr TEXT NOT NULL,
  away_name TEXT NOT NULL,
  home_score INTEGER,
  away_score INTEGER,
  status TEXT NOT NULL,
  status_detail TEXT DEFAULT '',
  period INTEGER DEFAULT 0,
  clock_display TEXT DEFAULT '',
  venue TEXT DEFAULT '',
  broadcast TEXT DEFAULT '',
  slug TEXT,
  video_ok_id TEXT,
  video_duration INTEGER,
  video_available INTEGER DEFAULT 0,
  video_checked_at TEXT,
  stats_synced_at TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_matches_date ON matches(date_utc);
CREATE INDEX IF NOT EXISTS idx_matches_status ON matches(status);
CREATE INDEX IF NOT EXISTS idx_matches_video ON matches(video_available);
CREATE INDEX IF NOT EXISTS idx_matches_league ON matches(league);

CREATE TABLE IF NOT EXISTS player_stats (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  team_abbr TEXT NOT NULL,
  player_id TEXT NOT NULL,
  player_name TEXT NOT NULL,
  position TEXT DEFAULT '',
  jersey TEXT DEFAULT '',
  starter INTEGER DEFAULT 0,
  stats_json TEXT NOT NULL,
  PRIMARY KEY (match_id, player_id)
);

CREATE TABLE IF NOT EXISTS team_stats (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  team_abbr TEXT NOT NULL,
  stats_json TEXT NOT NULL,
  PRIMARY KEY (match_id, team_abbr)
);

CREATE TABLE IF NOT EXISTS match_leaders (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  team_abbr TEXT NOT NULL,
  category TEXT NOT NULL,
  label TEXT NOT NULL,
  player TEXT NOT NULL,
  value TEXT NOT NULL,
  PRIMARY KEY (match_id, team_abbr, category)
);

CREATE TABLE IF NOT EXISTS plays (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  period INTEGER NOT NULL,
  clock_display TEXT NOT NULL,
  clock_sec INTEGER NOT NULL,
  wallclock TEXT NOT NULL,
  event_type TEXT NOT NULL,
  text_en TEXT NOT NULL,
  actor TEXT DEFAULT '',
  team_abbr TEXT DEFAULT '',
  home_score INTEGER,
  away_score INTEGER,
  scoring INTEGER DEFAULT 0,
  is_key INTEGER DEFAULT 0,
  PRIMARY KEY (match_id, seq)
);

CREATE TABLE IF NOT EXISTS subtitles (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  video_ts REAL NOT NULL,
  end_ts REAL,
  text_fr TEXT NOT NULL,
  speaker TEXT DEFAULT '',
  kind TEXT DEFAULT 'action',
  PRIMARY KEY (match_id, seq)
);

CREATE TABLE IF NOT EXISTS sync_anchors (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  period INTEGER NOT NULL,
  clock_sec INTEGER NOT NULL,
  video_ts REAL NOT NULL,
  method TEXT DEFAULT 'manual',
  wallclock TEXT,
  PRIMARY KEY (match_id, period, clock_sec)
);

CREATE TABLE IF NOT EXISTS sync_settings (
  match_id INTEGER PRIMARY KEY REFERENCES matches(id) ON DELETE CASCADE,
  global_offset REAL NOT NULL DEFAULT 0,
  quarter_offsets_json TEXT NOT NULL DEFAULT '{}',
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS audio_profiles (
  match_id INTEGER PRIMARY KEY REFERENCES matches(id) ON DELETE CASCADE,
  ok_id TEXT NOT NULL,
  window_sec REAL NOT NULL DEFAULT 1,
  rms_db_json TEXT NOT NULL,
  cuts_json TEXT NOT NULL DEFAULT '[]',
  analyzed_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS user_clips (
  id INTEGER PRIMARY KEY,
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  video_ts REAL NOT NULL,
  duration REAL,
  file_path TEXT,
  text_fr TEXT DEFAULT '',
  created_at TEXT NOT NULL
);

-- Traduction des commentaires : sous-titres (anglais transcrit + français)
-- et piste produite (vidéo source, modèles). Une piste n'est valable que pour
-- l'ok_id qui l'a produite : si le replay change, elle est refaite. Les
-- sous-titres sont publiés par tranches pendant le travail : la colonne
-- « complete » (ajoutée par migrate) ne passe à 1 qu'une fois tout le match
-- traduit.
CREATE TABLE IF NOT EXISTS commentary_cues (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  seq INTEGER NOT NULL,
  start_ts REAL NOT NULL,
  end_ts REAL NOT NULL,
  text_en TEXT NOT NULL,
  text_fr TEXT NOT NULL,
  untranslated INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (match_id, seq)
);

CREATE TABLE IF NOT EXISTS commentary_tracks (
  match_id INTEGER PRIMARY KEY REFERENCES matches(id) ON DELETE CASCADE,
  ok_id TEXT NOT NULL,
  transcribe_model TEXT NOT NULL,
  translate_model TEXT NOT NULL,
  cues INTEGER NOT NULL DEFAULT 0,
  untranslated INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL
);

-- Tronçons de la vidéo dont les sous-titres traduits sont publiés (traduction
-- à la demande : les tronçons ne sont pas faits dans l'ordre).
CREATE TABLE IF NOT EXISTS commentary_chunks (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  keep_from REAL NOT NULL,
  keep_to REAL NOT NULL,
  PRIMARY KEY (match_id, idx)
);

CREATE TABLE IF NOT EXISTS kv_cache (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS ingest_log (
  id INTEGER PRIMARY KEY,
  task TEXT NOT NULL,
  started_at TEXT NOT NULL,
  finished_at TEXT,
  ok INTEGER DEFAULT 0,
  detail TEXT DEFAULT ''
);
"#;

/// `AUTH_SCHEMA_SQL` : utilisateurs, sessions, paramètres.
pub const AUTH_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS users (
  id INTEGER PRIMARY KEY,
  username TEXT UNIQUE NOT NULL,
  password_hash TEXT NOT NULL,
  role TEXT NOT NULL DEFAULT 'user',
  created_at TEXT NOT NULL,
  last_login_at TEXT
);

-- Seul le SHA-256 du jeton de session est stocké : une copie de la base ne
-- donne aucune session utilisable.
CREATE TABLE IF NOT EXISTS sessions (
  token_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  label TEXT
);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(user_id);

CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
"#;

/// Doublage français (VF doublée, voix de synthèse) : pistes et tronçons doublés.
pub const DUB_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS dub_tracks (
  match_id INTEGER PRIMARY KEY REFERENCES matches(id) ON DELETE CASCADE,
  ok_id TEXT NOT NULL,
  commentary_key TEXT NOT NULL,
  -- Clés de voix utilisées (JSON : ["m12-s0","m12-s1"]).
  voices TEXT NOT NULL DEFAULT '[]',
  -- Commentateurs doublés et leur voix (JSON, voir media/dub : DubSpeakers).
  speakers TEXT NOT NULL DEFAULT '{}',
  complete INTEGER NOT NULL DEFAULT 0,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS dub_chunks (
  match_id INTEGER NOT NULL REFERENCES matches(id) ON DELETE CASCADE,
  idx INTEGER NOT NULL,
  start_ts REAL NOT NULL,
  end_ts REAL NOT NULL,
  file TEXT NOT NULL,
  -- Plages de parole française, en temps absolu de la vidéo (JSON [[s, e], …]).
  speech TEXT NOT NULL DEFAULT '[]',
  -- Empreinte des sous-titres doublés : un tronçon retraduit est redoublé.
  cues_sig TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  PRIMARY KEY (match_id, idx)
);
"#;

/// Conseil donné quand le dossier ou le fichier de la base n'est pas inscriptible.
const PERMISSION_HINT: &str = "Vérifiez que le volume est inscriptible par l'utilisateur du conteneur (uid 1000) : sur Unraid, chown -R 1000:1000 /mnt/user/appdata/basketland";

fn columns(c: &Connection, table: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = c.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = st.query_map([], |r| r.get::<_, String>("name"))?;
    rows.collect()
}

/// `migrate` : migrations de colonnes, idempotentes (`CREATE TABLE IF NOT
/// EXISTS` ne modifie pas une table existante).
pub fn migrate(c: &Connection) -> rusqlite::Result<()> {
    migrate_columns(c)?;
    // Une vidéo ok.ru = un seul match : doublons existants réglés, puis index
    // unique (sa propre transaction, jamais bloquante pour le démarrage).
    unique_video_ok_id(c);
    dub_tables(c)?;
    commentary_speech_end(c)
}

/// Migrations de colonnes, sans l'index unique.
fn migrate_columns(c: &Connection) -> rusqlite::Result<()> {
    let cols = columns(c, "matches")?;
    // Type de flux du replay : 'hls' ou 'mp4' ; NULL sur les lignes antérieures.
    if !cols.iter().any(|n| n == "video_kind") {
        c.execute_batch("ALTER TABLE matches ADD COLUMN video_kind TEXT")?;
    }
    // Notes ESPN de la rencontre (« NBA Cup - Group Play », « NBA Cup
    // Championship »…) : repère les matchs de la NBA Cup.
    if !cols.iter().any(|n| n == "competition") {
        c.execute_batch("ALTER TABLE matches ADD COLUMN competition TEXT DEFAULT ''")?;
    }
    // Diffusion télé en France (beIN SPORTS, lue dans le guide des
    // programmes) : liste JSON `[{"name": "beIN SPORTS 1", "live": true}]`.
    if !cols.iter().any(|n| n == "tv_fr") {
        c.execute_batch("ALTER TABLE matches ADD COLUMN tv_fr TEXT DEFAULT ''")?;
    }
    // Replay retenu en repli (iframe secondaire, peut-être un autre match) :
    // réexaminé par le job vidéo, jamais figé.
    if !cols.iter().any(|n| n == "video_provisional") {
        c.execute_batch(
            "ALTER TABLE matches ADD COLUMN video_provisional INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    // Stats ESPN : essais faits et prochain essai permis (délai croissant).
    if !cols.iter().any(|n| n == "stats_attempts") {
        c.execute_batch(
            "ALTER TABLE matches ADD COLUMN stats_attempts INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    if !cols.iter().any(|n| n == "stats_next_at") {
        c.execute_batch("ALTER TABLE matches ADD COLUMN stats_next_at TEXT")?;
    }
    let track = columns(c, "commentary_tracks")?;
    // Piste complète (1) ou publication partielle (0) ; les pistes
    // antérieures, écrites d'un bloc, sont complètes.
    if !track.iter().any(|n| n == "complete") {
        c.execute_batch(
            "ALTER TABLE commentary_tracks ADD COLUMN complete INTEGER NOT NULL DEFAULT 0",
        )?;
        c.execute_batch("UPDATE commentary_tracks SET complete = 1")?;
    }
    // Découpage de la piste : durée d'un tronçon et nombre total.
    if !track.iter().any(|n| n == "chunk_sec") {
        c.execute_batch("ALTER TABLE commentary_tracks ADD COLUMN chunk_sec INTEGER")?;
    }
    if !track.iter().any(|n| n == "chunks_total") {
        c.execute_batch("ALTER TABLE commentary_tracks ADD COLUMN chunks_total INTEGER")?;
    }
    // Mise en relief d'un sous-titre (0 ton normal, 1 voix qui monte, 2 moment fort).
    if !columns(c, "commentary_cues")?
        .iter()
        .any(|n| n == "emphasis")
    {
        c.execute_batch(
            "ALTER TABLE commentary_cues ADD COLUMN emphasis INTEGER NOT NULL DEFAULT 0",
        )?;
    }
    // Commentateur qui parle (n° de voix, NULL : inconnu) : une couleur par commentateur.
    if !columns(c, "commentary_cues")?
        .iter()
        .any(|n| n == "speaker")
    {
        c.execute_batch("ALTER TABLE commentary_cues ADD COLUMN speaker INTEGER")?;
    }
    // Libellé des sessions ouvertes par code (« Fire TV », « Google TV »…), NULL pour un navigateur.
    if !columns(c, "sessions")?.iter().any(|n| n == "label") {
        c.execute_batch("ALTER TABLE sessions ADD COLUMN label TEXT")?;
    }
    Ok(())
}

/// Une migration : s'exécute dans sa propre transaction (voir [`run_migrations`]).
pub type Migration = fn(&Connection) -> rusqlite::Result<()>;

/// Migrations numérotées : la n-ième porte `PRAGMA user_version` à n. Ne
/// jamais modifier une migration publiée : en ajouter une à la fin.
/// 1 = schéma et colonnes jusqu'ici (idempotent : les bases d'avant les
/// numéros, à 0, y passent sans dommage). 2 = tables du doublage français
/// (la version 1 les effaçait, le doublage étant alors retiré).
/// 3 = fin du dernier mot, distincte de la fin d'affichage du sous-titre.
pub const MIGRATIONS: &[Migration] = &[baseline, dub_tables, commentary_speech_end];

fn dub_tables(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(DUB_SCHEMA_SQL)
}

// Certaines bases créées en version 2 ont déjà la colonne. Les autres
// gardent NULL sur les anciens sous-titres, dont la fin de parole est inconnue.
fn commentary_speech_end(c: &Connection) -> rusqlite::Result<()> {
    if !columns(c, "commentary_cues")?
        .iter()
        .any(|n| n == "speech_end_ts")
    {
        c.execute_batch("ALTER TABLE commentary_cues ADD COLUMN speech_end_ts REAL")?;
    }
    Ok(())
}

/// La migration 3 a réparé la table, mais un échec mémorisé bloque encore
/// le lancement à la lecture. Les bases déjà migrées sont aussi concernées.
/// Seul le dernier résultat de ces traductions expire, sans toucher au journal,
/// aux pistes ou aux arrêts demandés par l'utilisateur.
fn recover_commentary_retries(c: &Connection) -> rusqlite::Result<usize> {
    const REASON: &str = "Traduction des commentaires impossible : table commentary_cues has no column named speech_end_ts";
    crate::db::tx_immediate(c, || {
        let n = c.execute(
            "DELETE FROM kv_cache
             WHERE key GLOB 'commentary:[0-9]*' AND key NOT GLOB 'commentary:*[^0-9]*'
               AND CASE WHEN json_valid(value) THEN
                 json_type(value, '$.ok') = 'false' AND json_extract(value, '$.reason') = ?1
               END",
            [REASON],
        )?;
        if n > 0 {
            // Ne valider la reprise que si la colonne existe réellement.
            commentary_speech_end(c)?;
        }
        Ok(n)
    })
}

/// Version du schéma que ce binaire sait lire et écrire.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

fn baseline(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(SCHEMA_SQL)?;
    c.execute_batch(AUTH_SCHEMA_SQL)?;
    migrate_columns(c)
}

/// Applique les migrations manquantes, chacune dans une transaction qui
/// pose aussi le nouveau `user_version` : un échec ou une panique n'en laisse
/// aucune moitié et la suivante reprend à la même étape. Base plus récente
/// que `steps` : refus (une ancienne image ne doit pas écrire dans un schéma
/// qu'elle ne connaît pas).
pub fn run_migrations(c: &Connection, steps: &[Migration]) -> Result<(), String> {
    let current: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let known = steps.len() as i64;
    if current > known {
        return Err(format!(
            "la base est plus récente que ce serveur (version {current}, connue : {known}) : mettez l'image à jour ou restaurez une sauvegarde"
        ));
    }
    for (i, step) in steps.iter().enumerate().skip(current as usize) {
        let n = i + 1;
        crate::db::tx_immediate(c, || {
            step(c)?;
            c.execute_batch(&format!("PRAGMA user_version = {n}"))
        })
        .map_err(|e| format!("migration {n} : {e}"))?;
    }
    Ok(())
}

/// Index unique partiel : une vidéo ok.ru n'est associée qu'à un seul match.
pub const VIDEO_OK_ID_INDEX: &str = "CREATE UNIQUE INDEX idx_matches_video_ok_id ON matches(video_ok_id) WHERE video_ok_id IS NOT NULL AND video_ok_id <> ''";

/// Règle les doublons de `video_ok_id` puis crée l'index unique, dans une
/// transaction. Pour chaque vidéo associée à plusieurs matchs, le match
/// gardé est le plus fiable : ancres manuelles ou OCR posées dessus, sinon le
/// plus ancien (coup d'envoi, puis id). Les autres repassent en recherche
/// (replay et données liées effacés, voir [`crate::ingest_db::dissociate_video`]).
///
/// Ne fait jamais échouer le démarrage : une erreur est journalisée et la
/// base reste utilisable sans l'index (nouvel essai au démarrage suivant).
/// Rend le nombre de matchs remis en recherche.
pub fn unique_video_ok_id(c: &Connection) -> usize {
    let run = || -> rusqlite::Result<usize> {
        let exists: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = 'idx_matches_video_ok_id')",
            [],
            |r| r.get(0),
        )?;
        if exists {
            return Ok(0);
        }
        let t = c.unchecked_transaction()?;
        let losers: Vec<(i64, String)> = {
            let mut st = c.prepare(
                "SELECT id, video_ok_id FROM (
                   SELECT m.id, m.video_ok_id, ROW_NUMBER() OVER (
                     PARTITION BY m.video_ok_id
                     ORDER BY EXISTS(SELECT 1 FROM sync_anchors a WHERE a.match_id = m.id AND a.method IN ('manual', 'ocr')) DESC,
                              m.date_utc, m.id) AS rang
                   FROM matches m WHERE m.video_ok_id IS NOT NULL AND m.video_ok_id <> '')
                 WHERE rang > 1 ORDER BY id",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (id, ok_id) in &losers {
            eprintln!("[schema] replay ok.ru/{ok_id} associé à plusieurs matchs : match {id} remis en recherche");
            crate::ingest_db::dissociate_video(c, *id, false)?;
        }
        c.execute_batch(VIDEO_OK_ID_INDEX)?;
        t.commit()?;
        Ok(losers.len())
    };
    run().unwrap_or_else(|e| {
        eprintln!("[schema] index unique des replays non créé : {e}");
        0
    })
}

/// Fournisseur OpenAI retiré (traduction locale par défaut, MiniMax en option
/// explicite) : le moteur `openai` devient `local` et la clé OpenAI enregistrée
/// est effacée. Les réglages MiniMax (clé, modèle, case) ne bougent pas.
/// Idempotent ; une erreur est journalisée sans empêcher le démarrage.
pub fn retire_openai_settings(c: &Connection) {
    let run = || -> rusqlite::Result<usize> {
        let mut n = c.execute(
            "UPDATE settings SET value = 'local' WHERE key = 'translate_engine' AND value = 'openai'",
            [],
        )?;
        n += c.execute(
            "DELETE FROM settings WHERE key IN ('openai_api_key', 'openai_model')",
            [],
        )?;
        Ok(n)
    };
    match run() {
        Ok(0) => {}
        Ok(n) => println!(
            "[schema] fournisseur OpenAI retiré : {n} réglage(s) migré(s) ou effacé(s) (moteur de traduction : local)"
        ),
        Err(e) => eprintln!("[schema] migration des réglages OpenAI : {e}"),
    }
}

/// Crée la base au besoin et applique schéma et migrations (`openDatabase`).
/// Erreurs : message de Node, avec le conseil sur les droits du volume.
pub fn ensure_schema(file: &Path) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| {
            format!(
                "Impossible de créer le répertoire de la base ({}) : {e}. {PERMISSION_HINT}",
                dir.display()
            )
        })?;
    }
    let c = Connection::open(file).map_err(|e| {
        format!(
            "Impossible d'ouvrir la base SQLite ({}) : {e}. {PERMISSION_HINT}",
            file.display()
        )
    })?;
    let run = || -> rusqlite::Result<()> {
        c.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;",
        )?;
        Ok(())
    };
    run().map_err(|e| format!("schéma de la base ({}) : {e}", file.display()))?;
    run_migrations(&c, MIGRATIONS)
        .map_err(|e| format!("schéma de la base ({}) : {e}", file.display()))?;
    match recover_commentary_retries(&c) {
        Ok(0) => {}
        Ok(n) => println!(
            "[schema] reprise autorisée pour {n} traduction(s) bloquée(s) par speech_end_ts"
        ),
        Err(e) => eprintln!(
            "[schema] reprise des traductions bloquées par speech_end_ts impossible : {e}"
        ),
    }
    unique_video_ok_id(&c);
    retire_openai_settings(&c);
    Ok(())
}
