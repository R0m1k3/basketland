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
use basketland_server::media::voices::{VoiceRegistry, VoiceTurn};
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

#[test]
fn protocole_reverb_sans_gpu() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../scripts/tests/test_voice_batch.py");
    let status = Command::new("python3").arg(script).status().unwrap();
    assert!(status.success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn synthese_par_lots_et_repli_individuel() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    for mode in ["yes", "fail"] {
        let t = setup().await;
        set_env("FAKE_VOICE_BATCH", mode);
        let (r, _) = run(&t).await;
        set_env("FAKE_VOICE_BATCH", "no");
        assert!(r.unwrap().ok);
        assert_eq!(t.dub.manifest(A).status, "ready");
        let o = ops(&t.log);
        let mut count = 0;
        for batch in o.iter().filter(|x| x["op"] == "synth_batch") {
            let lines = batch["lines"].as_array().unwrap();
            assert!((1..=4).contains(&lines.len()));
            count += lines.len();
        }
        let batch = o.iter().filter_map(|x| x["lines"].as_array()).flatten();
        let single = o.iter().filter(|x| x["op"] == "synth");
        for line in batch.chain(single) {
            assert!(line["slot"].as_f64().unwrap() > 0.0);
            assert!(matches!(line["emphasis"].as_i64(), Some(0..=2)));
        }
        assert!(count > 0);
        assert_eq!(o.iter().any(|x| x["op"] == "synth"), mode == "fail");
    }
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
    setup_with(None).await
}

async fn setup_with(real: Option<(String, f64)>) -> T {
    let dir = env_setup();
    let db = fresh_db(dir.path());
    insert_match(&db, A, Some(DURATION));
    set_env("COMMENTARY_CHUNK_SEC", "600");
    if std::env::var("VOICE_REAL").is_err() {
        set_env("VOICE_PYTHON", "python3");
        set_env("VOICE_WORKER", &helper("fake_voice_worker.py"));
    }
    let log = dir.path().join("voice.log").to_string_lossy().into_owned();
    set_env("FAKE_LOG", &log);
    set_env("FAKE_VOICE_BATCH", "no");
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
    let deps = dub_deps_with(&cdeps, real);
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

/// `real` : vrai son (fichier, décalage entre le temps du match et celui du fichier).
fn dub_deps_with(c: &CommentaryDeps, real: Option<(String, f64)>) -> DubDeps {
    let base = DubDeps::defaults(basketland_server::video::Video::new());
    DubDeps {
        resolve_stream: c.resolve_stream.clone(),
        // Un vrai son (le sexe de la voix est estimé dessus) : sinus de 150 Hz.
        extract: Arc::new(move |r| {
            let real = real.clone();
            Box::pin(async move {
                let mut cmd = Command::new("ffmpeg");
                cmd.args(["-y", "-v", "error"]);
                if let Some((file, offset)) = &real {
                    cmd.arg("-ss").arg(format!("{}", r.start + offset)).args([
                        "-t",
                        &format!("{}", r.length.min(60.0)),
                        "-i",
                        file,
                    ]);
                } else {
                    cmd.args(["-f", "lavfi", "-i"]).arg(format!(
                        "sine=frequency=150:duration={}",
                        r.length.min(60.0)
                    ));
                }
                let ok = cmd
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
async fn meme_voix_pour_la_passe_entre_deux_troncons_puis_reaction_distincte() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    let dir = basketland_server::media::commentary::work_dir(&ok_id(&t.db, A));
    let mut reg = VoiceRegistry::default();
    let labels = reg.label_chunk(
        0,
        &[
            VoiceTurn {
                start: 5.0,
                end: 23.0,
                emb: vec![1.0, 0.0],
            },
            VoiceTurn {
                start: 30.0,
                end: 46.0,
                emb: vec![0.0, 1.0],
            },
        ],
    );
    assert_eq!(labels, [Some(0), Some(1)]);
    std::fs::write(dir.join("voices.json"), reg.to_json().to_string()).unwrap();

    // À 600 s, une nouvelle fenêtre identifie à tort la voix 0. Elle
    // n'intervient réellement qu'à la réaction qui suit le tir.
    t.db.with(|c| {
        c.execute("DELETE FROM commentary_cues WHERE match_id = ?1 AND start_ts BETWEEN 590 AND 610", [A])?;
        c.execute(
            "INSERT INTO commentary_cues (match_id, seq, start_ts, end_ts, speech_end_ts, text_en, text_fr, untranslated, emphasis, speaker) VALUES
            (?1, 199999, 598, 599.95, 599.90, 'Tatum kicks it out to', 'Tatum ressort pour', 0, 0, 1),
            (?1, 290001, 600, 601.5, 601.4, 'White for three!', 'White à trois points.', 0, 2, 0),
            (?1, 290002, 601.6, 603, 602.8, 'What a shot!', 'Quel tir.', 0, 2, 0),
            (?1, 290003, 604, 605.2, 604.6, 'He''s got', 'Il a', 0, 0, 1),
            (?1, 290004, 605.3, 606.5, 605.8, 'the ball.', 'le ballon.', 0, 0, 0)",
            [A]
        )
    }).unwrap();
    let (r, _) = run(&t).await;
    assert!(r.unwrap().ok);
    let log = ops(&t.log);
    let key = |fr: &str| {
        let line = log
            .iter()
            .find(|x| x["op"] == "synth" && x["text"] == fr)
            .unwrap();
        line["key"].as_str().unwrap()
    };
    assert_eq!(key("Tatum ressort pour"), format!("m{A}-s1"));
    assert_eq!(key("White à trois points !"), key("Tatum ressort pour"));
    assert_eq!(key("Quel tir !"), format!("m{A}-s0"));
    // L'écran laisse 0,1 s entre les deux lignes, la parole s'arrête 0,7 s.
    assert_eq!(key("Il a"), format!("m{A}-s1"));
    assert_eq!(key("le ballon."), format!("m{A}-s0"));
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

/// Phrase d'un commentateur (7 s, 13 mots) : l'extrait de référence attendu.
const GALLO: &str =
    "That hallowed 84 draft with Hakeem Olajuwon, Michael Jordan, Sam Perkins, Charles Barkley.";

/// Remplace dans le tronçon 0 les mots de 9,9 s à 17,2 s par la phrase `GALLO`
/// dite d'une traite (10,0 – 17,0 s) et étiquette la voix du commentateur
/// (prises de parole + `voices.json`), comme le ferait la transcription avec
/// empreintes : le doublage doit alors cloner cette voix (et non la prédéfinir).
fn inject_voice(t: &T) {
    let ok = ok_id(&t.db, A);
    let dir = basketland_server::media::commentary::work_dir(&ok);
    let file = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("chunk-00000-")
                && p.extension().is_some_and(|x| x == "json")
        })
        .expect("tronçon 0 transcrit");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let words: Vec<&str> = GALLO.split(' ').collect();
    let step = 7.0 / words.len() as f64;
    let tr = v["transcript"].as_object_mut().unwrap();
    let ws = tr["words"].as_array_mut().unwrap();
    ws.retain(|w| w["start"].as_f64().unwrap() < 9.9 || w["start"].as_f64().unwrap() > 17.2);
    for (i, w) in words.iter().enumerate() {
        let a = 10.0 + i as f64 * step;
        ws.push(serde_json::json!({ "word": format!(" {w}"), "start": a, "end": a + step * 0.9 }));
    }
    ws.sort_by(|a, b| {
        a["start"]
            .as_f64()
            .unwrap()
            .total_cmp(&b["start"].as_f64().unwrap())
    });
    // Deux prises de parole de la même voix (assez de parole pour devenir un commentateur).
    let turns = [
        VoiceTurn {
            start: 9.9,
            end: 17.2,
            emb: vec![1.0, 0.0, 0.0, 0.0],
        },
        VoiceTurn {
            start: 30.0,
            end: 36.0,
            emb: vec![1.0, 0.02, 0.0, 0.0],
        },
    ];
    tr.insert(
        "voices".into(),
        Value::Array(turns.iter().map(VoiceTurn::to_json).collect()),
    );
    std::fs::write(&file, serde_json::to_string(&v).unwrap()).unwrap();
    let mut reg = VoiceRegistry::default();
    let labels = reg.label_chunk(0, &turns);
    assert_eq!(labels, [Some(0), Some(0)]);
    std::fs::write(
        dir.join("voices.json"),
        serde_json::to_string(&reg.to_json()).unwrap(),
    )
    .unwrap();
    // La première réplique (10 s) est dite par cette voix.
    t.db.with(|c| c.execute("UPDATE commentary_cues SET speaker = 0 WHERE match_id = ?1 AND start_ts BETWEEN 9 AND 18", [A]))
        .unwrap();
}

/// Les voix clonées : tronçon étiqueté → `pick_reference` → `voice` (extrait
/// exact et texte anglais exact) → `synth` avec cette clé, jamais `preset`.
async fn clone_flow(t: &T) {
    inject_voice(t);
    let (r, _) = run(t).await;
    let r = r.unwrap();
    assert!(r.ok, "{r:?}");
    assert_eq!(t.dub.manifest(A).status, "ready");
    // Avec le vrai worker, pas de journal des requêtes : on s'en tient au bilan.
    if std::env::var("VOICE_REAL").is_err() {
        let o = ops(&t.log);
        let key = format!("m{A}-s0");
        let voice = o
            .iter()
            .find(|x| x["op"] == "voice")
            .unwrap_or_else(|| panic!("aucun clonage : {o:?}"));
        assert_eq!(voice["key"], key);
        assert_eq!(voice["language"], "en");
        // Texte anglais exact de l'extrait, borné au premier et au dernier mot.
        let text = voice["text"].as_str().unwrap().trim();
        assert!(
            GALLO.contains(text) && text.split(' ').count() >= 5,
            "{text}"
        );
        let (a, b) = (
            voice["start"].as_f64().unwrap(),
            voice["end"].as_f64().unwrap(),
        );
        assert!((3.0..=12.0).contains(&(b - a)), "{a}-{b}");
        assert!(
            o.iter().all(|x| !(x["op"] == "preset" && x["key"] == key)),
            "la voix clonée ne doit pas être prédéfinie"
        );
        let synth = o
            .iter()
            .filter(|x| x["op"] == "synth" && x["key"] == key)
            .count();
        assert!(synth > 0, "aucune réplique dite par la voix clonée : {o:?}");
        // Le clonage précède la première synthèse de cette voix.
        let ip = |op: &str| {
            o.iter()
                .position(|x| x["op"] == op && x["key"] == key)
                .unwrap()
        };
        assert!(ip("voice") < ip("synth"));
    }
    let stats =
        t.db.with(|c| basketland_server::media::dub::recent_dub_runs(c, 5))
            .unwrap();
    assert_eq!(stats[0]["voicesCloned"], 1, "{}", stats[0]);
    assert_eq!(stats[0]["voicesPreset"], 0, "{}", stats[0]);
    assert_eq!(stats[0]["failed"], 0, "{}", stats[0]);
    assert!(stats[0]["lines"].as_i64().unwrap() >= 5, "{}", stats[0]);
    // Chaque tronçon publié est un vrai .m4a.
    for c in &t.dub.manifest(A).chunks {
        let f = t.dub.chunk_path(A, c.idx).unwrap();
        assert_eq!(f.extension().unwrap(), "m4a");
        assert!(duration_of(&f) > 1.0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn voix_clonee_sur_le_commentateur_du_tronçon() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    clone_flow(&t).await;
}

/// Essai avec le VRAI worker Reverb-TTS (CPU, lent : plusieurs minutes) :
/// `VOICE_REAL=1 VOICE_PYTHON=<python du venv> VOICE_WORKER=<repo>/scripts/voice_worker.py
/// VOICE_DEVICE=cpu MODELS_DIR=<dossier contenant voice/ avec le modèle>
/// VOICE_SRC=<wav : Gallo à 33,3 – 40,3 s> cargo test --test dub vraie_voix -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "vrai worker de voix (Reverb-TTS sur CPU) : voir la doc du test"]
async fn vraie_voix_reverb_clone_et_m4a() {
    let _g = LOCK.lock().await;
    let src = std::env::var("VOICE_SRC").expect("VOICE_SRC (wav source)");
    assert!(std::env::var("VOICE_REAL").is_ok(), "VOICE_REAL=1 requis");
    // Le temps 10 s du match = 33,3 s du fichier.
    let t = setup_with(Some((src, 23.3))).await;
    clone_flow(&t).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dossier_de_travail_d_un_match_double_garde_a_l_elagage() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    let (r, _) = run(&t).await;
    assert!(r.unwrap().ok);
    let dir = basketland_server::media::commentary::work_dir(&ok_id(&t.db, A));
    let age = || {
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(20 * 86_400);
        std::fs::File::open(&dir)
            .unwrap()
            .set_modified(old)
            .unwrap();
    };
    // Élagage périodique (dossiers de plus de 10 jours) : celui d'un match doublé reste.
    age();
    t.dub.commentary().enqueue_recent(None, None);
    assert!(dir.exists(), "les mots et voix servent aux références");
    // Plus de piste de doublage : le dossier redevient élagable.
    t.db.with(|c| c.execute("DELETE FROM dub_tracks WHERE match_id = ?1", [A]))
        .unwrap();
    age();
    t.dub.commentary().enqueue_recent(None, None);
    assert!(!dir.exists());
}
