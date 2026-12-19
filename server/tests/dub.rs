//! VF doublée : service `Dub` de bout en bout avec le vrai client de voix
//! (`VoiceSession`) branché sur le faux worker `fake_voice_worker.py` et le
//! vrai montage ffmpeg ; la traduction vient du faux pipeline des commentaires.

#[path = "helpers/commentary_kit.rs"]
mod kit;

use basketland_server::media::abort::AbortSignal;
use basketland_server::media::commentary::{CommentaryControl, CommentaryDeps, Job};
use basketland_server::media::dub::{
    Dub, DubControl, DubDeps, DubOptions, DubOutcome, DubProgress,
};
use basketland_server::media::voice_ai::VoiceSession;
use kit::*;
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

const A: i64 = 401000001;

fn helper(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/helpers")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn ffmpeg_ok() -> bool {
    Command::new("ffmpeg").arg("-version").output().is_ok()
        && Command::new("python3").arg("--version").output().is_ok()
}

struct T {
    _dir: tempfile::TempDir,
    db: basketland_server::db::Db,
    dub: Dub,
    deps: DubDeps,
    log: String,
}

/// Match A traduit par le faux pipeline, puis un service de doublage avec
/// extraction réelle d'un sinus (ffmpeg), faux worker de voix et montage réel.
async fn setup() -> T {
    let dir = env_setup();
    let db = fresh_db(dir.path());
    insert_match(&db, A, Some(DURATION));
    set_env("COMMENTARY_CHUNK_SEC", "600");
    set_env("VOICE_PYTHON", "python3");
    set_env("VOICE_WORKER", &helper("fake_voice_worker.py"));
    let log = dir.path().join("voice.log").to_string_lossy().into_owned();
    set_env("FAKE_LOG", &log);
    let (cdeps, _) = fake_deps(Fake::default());
    let (svc, _clock) = service(&db, cdeps.clone());
    let r = svc
        .run_commentary(
            &Job::new(A, false),
            Arc::new(|_| {}),
            AbortSignal::new(),
            &cdeps,
            &CommentaryControl::run_to_end(),
        )
        .await
        .unwrap();
    assert!(r.ok, "{r:?}");
    let deps = dub_deps(&cdeps);
    let dub = Dub::with_options(
        svc,
        deps.clone(),
        DubOptions {
            ffmpeg_available: Arc::new(|| true),
            voice_available: Arc::new(|| true),
            log: Arc::new(|_, _| {}),
        },
    );
    T {
        _dir: dir,
        db,
        dub,
        deps,
        log,
    }
}

fn dub_deps(c: &CommentaryDeps) -> DubDeps {
    let base = DubDeps::defaults(basketland_server::video::Video::new());
    DubDeps {
        resolve_stream: c.resolve_stream.clone(),
        // Un vrai son (le sexe de la voix est estimé dessus) : sinus de 150 Hz.
        extract: Arc::new(|r| {
            Box::pin(async move {
                let ok = Command::new("ffmpeg")
                    .args(["-y", "-v", "error", "-f", "lavfi", "-i"])
                    .arg(format!(
                        "sine=frequency=150:duration={}",
                        r.length.min(60.0)
                    ))
                    .args(["-ar", "16000", "-ac", "1", "-f", "wav"])
                    .arg(&r.out_file)
                    .status()
                    .map_err(|e| e.to_string())?
                    .success();
                ok.then_some(()).ok_or_else(|| "ffmpeg".to_string())
            })
        }),
        extract_dash: None,
        open_voice: Arc::new(|signal| {
            Box::pin(async move { VoiceSession::open(Some(&signal)).await })
        }),
        assemble: base.assemble,
    }
}

async fn run(t: &T) -> (Result<DubOutcome, String>, Vec<DubProgress>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let e2 = events.clone();
    let r = t
        .dub
        .run_dub(
            &basketland_server::media::dub::DubJob { match_id: A },
            Arc::new(move |p| e2.lock().unwrap().push(p)),
            AbortSignal::new(),
            &t.deps,
            &DubControl::run_to_end(),
        )
        .await;
    let ev = events.lock().unwrap().clone();
    (r, ev)
}

fn duration_of(file: &std::path::Path) -> f64 {
    let o = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0)
}

fn ops(log: &str) -> Vec<Value> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn double_un_match_traduit_de_bout_en_bout() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    assert_eq!(t.dub.manifest(A).status, "none");
    let (r, events) = run(&t).await;
    let r = r.unwrap();
    assert!(r.ok, "{r:?}");
    assert!(!events.is_empty());

    // Manifeste prêt, chaque tronçon est un vrai .m4a de la bonne durée.
    let m = t.dub.manifest(A);
    assert_eq!(m.status, "ready", "{:?}", m.reason);
    assert!(!m.chunks.is_empty());
    for c in &m.chunks {
        let f = t.dub.chunk_path(A, c.idx).expect("fichier du tronçon");
        assert_eq!(f.extension().unwrap(), "m4a");
        let want = c.end - c.start;
        assert!(
            (duration_of(&f) - want).abs() < 0.5,
            "{} vs {want}",
            duration_of(&f)
        );
        assert!(c.speech.as_array().is_some_and(|a| !a.is_empty()));
    }
    // Aucun .part ne reste.
    let dir = basketland_server::media::dub::dub_dir(A);
    let parts = std::fs::read_dir(&dir)
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "part"))
                .count()
        })
        .unwrap_or(0);
    assert_eq!(parts, 0);

    // Protocole : une voix créée (prédéfinie ou clonée) avant toute synthèse en français.
    let o = ops(&t.log);
    let first_synth = o.iter().position(|x| x["op"] == "synth").unwrap();
    assert!(o[..first_synth]
        .iter()
        .any(|x| x["op"] == "voice" || x["op"] == "preset"));
    assert!(o
        .iter()
        .filter(|x| x["op"] == "synth")
        .all(|x| x["language"] == "fr"));

    // Bilan du match en base (kv dub-stats:<id>).
    let stats =
        t.db.with(|c| basketland_server::media::dub::recent_dub_runs(c, 5))
            .unwrap();
    assert_eq!(stats.len(), 1);
    assert_eq!(stats[0]["matchId"], A);
    assert!(stats[0]["lines"].as_i64().unwrap() > 0);
    assert_eq!(stats[0]["finished"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn effacer_supprime_la_piste_et_les_fichiers() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    let (r, _) = run(&t).await;
    assert!(r.unwrap().ok);
    assert_eq!(t.dub.manifest(A).status, "ready");
    t.dub.erase(A).unwrap();
    assert_eq!(t.dub.manifest(A).status, "none");
    assert!(!basketland_server::media::dub::dub_dir(A).exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tronçon_retraduit_perd_son_doublage() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    let (r, _) = run(&t).await;
    assert!(r.unwrap().ok);
    let before = t.dub.manifest(A).chunks.len();
    assert!(before > 0);
    // Une réplique retraduite : son tronçon perd son doublage jusqu'à ce qu'il soit refait.
    let seq: i64 =
        t.db.with(|c| {
            c.query_row(
                "SELECT MIN(seq) FROM commentary_cues WHERE match_id = ?1",
                [A],
                |r| r.get(0),
            )
        })
        .unwrap();
    t.db.with(|c| {
        basketland_server::commentary_db::set_commentary_cue_translation(c, A, seq, "Autre texte.")
    })
    .unwrap();
    let m = t.dub.manifest(A);
    assert_ne!(m.status, "ready");
    // Le doublage reprend et ne refait que ce tronçon.
    let n_synth = ops(&t.log).iter().filter(|x| x["op"] == "synth").count();
    let (r, _) = run(&t).await;
    assert!(r.unwrap().ok);
    assert_eq!(t.dub.manifest(A).status, "ready");
    assert!(ops(&t.log).iter().filter(|x| x["op"] == "synth").count() > n_synth);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sans_moteur_de_voix_le_doublage_est_desactive() {
    let _g = LOCK.lock().await;
    let dir = env_setup();
    let db = fresh_db(dir.path());
    insert_match(&db, A, Some(DURATION));
    let (cdeps, _) = fake_deps(Fake::default());
    let (svc, _) = service(&db, cdeps);
    let dub = Dub::with_options(
        svc,
        DubDeps::defaults(basketland_server::video::Video::new()),
        DubOptions {
            ffmpeg_available: Arc::new(|| true),
            voice_available: Arc::new(|| false),
            log: Arc::new(|_, _| {}),
        },
    );
    let m = dub.manifest(A);
    assert_eq!(m.status, "disabled");
    assert!(m.reason.is_some());
}
