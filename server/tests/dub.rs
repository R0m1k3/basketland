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

#[tokio::test]
async fn une_voix_sans_reponse_ferme_aussi_les_copies_de_la_session() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    let session = VoiceSession::open(None).await.unwrap();
    let copy = session.clone();
    set_env("VOICE_REQUEST_TIMEOUT_MS", "300");
    let stopped = session.preset("SANS_REPONSE", "male", None).await;
    unset_env("VOICE_REQUEST_TIMEOUT_MS");
    assert!(stopped.unwrap_err().message().contains("ne répond plus"));
    let error = copy
        .preset("VOIX_SUIVANTE", "female", None)
        .await
        .unwrap_err();
    assert_eq!(error.message(), "session des voix fermée");
    session.close().await;
    let events = ops(&t.log);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["key"], "SANS_REPONSE");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn synthese_par_lots_et_repli_individuel() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    for mode in ["yes", "fail"] {
        let t = setup().await;
        inject_voice(&t);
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
        // Signal de test pour les extractions du faux moteur.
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
    run_at(t, 0.0).await
}

async fn run_at(t: &T, target: f64) -> (Result<DubOutcome, String>, Vec<DubProgress>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let e2 = events.clone();
    let r = t
        .dub
        .run_dub(
            &basketland_server::media::dub::DubJob { match_id: A },
            Arc::new(move |p| e2.lock().unwrap().push(p)),
            AbortSignal::new(),
            &t.deps,
            &DubControl {
                target: Arc::new(move || target),
                ..DubControl::run_to_end()
            },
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
async fn une_traduction_entierement_absente_ne_publie_pas_une_vf_muette() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    inject_voice(&t);
    let first =
        t.db.with(|c| {
            c.execute(
                "UPDATE commentary_cues SET untranslated=1, text_fr=text_en WHERE match_id=?1",
                [A],
            )?;
            c.execute(
                "UPDATE commentary_tracks SET untranslated=cues WHERE match_id=?1",
                [A],
            )?;
            c.query_row(
                "SELECT MIN(seq) FROM commentary_cues WHERE match_id=?1",
                [A],
                |r| r.get::<_, i64>(0),
            )
        })
        .unwrap();
    let req = t.dub.request(A);
    assert!(!req.queued && !req.started);
    assert!(req.message.contains("Aucune phrase"));
    let (result, _) = run(&t).await;
    assert!(!result.unwrap().ok);
    assert!(ops(&t.log).is_empty());
    let m = t.dub.manifest(A);
    assert_eq!(m.status, "failed");
    assert!(m.chunks.is_empty());
    assert_eq!(m.reason.as_deref(), Some(req.message.as_str()));
    assert!(t.dub.chunk_path(A, 0).is_none());

    // Corriger une seule phrase rend le doublage possible. Les tronçons
    // silencieux restent autorisés pour ne pas déplacer les suivants.
    t.db.with(|c| {
        basketland_server::commentary_db::set_commentary_cue_translation(
            c,
            A,
            first,
            "Le rebond est pour Denver.",
        )
    })
    .unwrap();
    let (result, _) = run(&t).await;
    assert!(result.unwrap().ok);
    let m = t.dub.manifest(A);
    assert_eq!(m.status, "ready");
    assert!(m
        .chunks
        .iter()
        .any(|c| c.speech.as_array().is_some_and(|s| !s.is_empty())));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn double_un_match_traduit_de_bout_en_bout() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    inject_voice(&t);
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
    inject_voice(&t);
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
    // Ce scénario sans enregistrement vérifie les changements de voix du duo.
    use basketland_server::settings;
    t.db.with(|c| settings::setting_set(c, settings::keys::DUB_VOICE_MODE, Some("duo")))
        .unwrap();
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
    // Le duo demandé explicitement garde ses deux timbres.
    for (sp, gender) in [(0, "male"), (1, "female")] {
        assert!(log.iter().any(|op| op["op"] == "preset"
            && op["key"] == format!("m{A}-s{sp}")
            && op["gender"] == gender));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn une_replique_qui_deborde_ne_couvre_pas_le_troncon_suivant_apres_un_saut() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    inject_voice(&t);
    t.db.with(|c| {
        c.execute("DELETE FROM commentary_cues WHERE match_id = ?1", [A])?;
        c.execute(
            "INSERT INTO commentary_cues (match_id, seq, start_ts, end_ts, speech_end_ts, text_en, text_fr, untranslated, emphasis, speaker) VALUES
            (?1, 199999, 599.4, 599.95, 599.90, 'Tatum with the shot!', 'Tatum prend le tir !', 0, 0, 1),
            (?1, 200001, 600, 602, 601.8, 'Off the rim.', 'Sur le cercle.', 0, 0, 0)",
            [A]
        )
    }).unwrap();
    // Un saut dans le match fait produire la deuxième piste avant la première.
    let (r, events) = run_at(&t, 601.0).await;
    assert!(r.unwrap().ok);
    assert_eq!(events.iter().find_map(|e| e.chunk), Some(1));
    let m = t.dub.manifest(A);
    let end = m.chunks.iter().find(|c| c.idx == 0).unwrap().speech[0][1]
        .as_f64()
        .unwrap();
    let start = m.chunks.iter().find(|c| c.idx == 1).unwrap().speech[0][0]
        .as_f64()
        .unwrap();
    assert!(end > 600.0);
    assert!(
        (start - end - 0.05).abs() < 0.01,
        "fin {end}, reprise {start}"
    );

    // Une fois les deux voix calées, une reprise ne doit rien régénérer.
    let count = ops(&t.log).iter().filter(|x| x["op"] == "synth").count();
    assert!(run(&t).await.0.unwrap().ok);
    assert_eq!(
        ops(&t.log).iter().filter(|x| x["op"] == "synth").count(),
        count
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn le_duo_ignore_une_reference_valide_et_conserve_son_mode_a_la_reprise() {
    use basketland_server::{dub_db, media::dub::DubSpeakers, settings};
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    inject_voice(&t);
    t.db.with(|c| {
        settings::setting_set(c, settings::keys::DUB_VOICE_MODE, Some("duo"))?;
        settings::setting_set(c, settings::keys::DUB_PRONUNCIATIONS, Some("Wemby = Ouèm-bi"))?;
        c.execute(
            "UPDATE commentary_cues SET text_fr = 'Wemby au rebond !' WHERE match_id = ?1 AND seq = (SELECT MIN(seq) FROM commentary_cues WHERE match_id = ?1)",
            [A],
        )?;
        Ok(())
    }).unwrap();
    assert!(run(&t).await.0.unwrap().ok);
    let state = || {
        let track = t.db.with(|c| dub_db::get_dub_track(c, A)).unwrap().unwrap();
        DubSpeakers::parse(&track.speakers)
    };
    assert!(state().duo);
    assert_eq!(state().pronunciations, "Wemby = Ouèm-bi");
    assert!(!DubSpeakers::parse(r#"{"map":{},"voices":{}}"#).duo);
    let before = ops(&t.log);
    assert!(before.iter().any(|op| op["op"] == "preset"));
    assert!(!before.iter().any(|op| op["op"] == "voice"));
    assert!(before.iter().any(
        |op| op["op"] == "synth" && op["text"].as_str().is_some_and(|s| s.contains("Ouèm-bi"))
    ));
    assert_eq!(
        rows(
            &t.db,
            "SELECT text_fr FROM commentary_cues ORDER BY seq LIMIT 1"
        )[0]["text_fr"],
        "Wemby au rebond !"
    );
    // Une correction de sous-titre redemande le tronçon. Le réglage global
    // entre-temps ne doit pas faire changer la voix de cette piste.
    t.db.with(|c| {
        settings::setting_set(c, settings::keys::DUB_VOICE_MODE, Some("original"))?;
        settings::setting_set(c, settings::keys::DUB_PRONUNCIATIONS, None)?;
        let seq: i64 = c.query_row(
            "SELECT MIN(seq) FROM commentary_cues WHERE match_id = ?1",
            [A],
            |row| row.get(0),
        )?;
        basketland_server::commentary_db::set_commentary_cue_translation(
            c,
            A,
            seq,
            "Wemby marque !",
        )
    })
    .unwrap();
    assert!(run(&t).await.0.unwrap().ok);
    assert!(state().duo);
    let after = ops(&t.log);
    assert!(after.len() > before.len());
    assert!(after[before.len()..].iter().any(
        |op| op["op"] == "synth" && op["text"].as_str().is_some_and(|s| s.contains("Ouèm-bi"))
    ));
    assert!(!after.iter().any(|op| op["op"] == "voice"));
    let refs = basketland_server::media::dub::dub_dir(A).join("refs");
    assert!(std::fs::read_dir(refs)
        .ok()
        .is_none_or(|mut d| d.next().is_none()));
}

/// Faux MiniMax : requêtes de synthèse reçues, et nombre de prises avant
/// l'épuisement du quota (`None` : jamais).
#[derive(Clone, Default)]
struct FakeMiniMax {
    asked: Arc<Mutex<Vec<Value>>>,
    left: Arc<Mutex<Option<usize>>>,
}

impl FakeMiniMax {
    async fn start(&self) -> String {
        use axum::{extract::State, routing, Json, Router};
        use serde_json::json;
        async fn speak(State(f): State<FakeMiniMax>, Json(body): Json<Value>) -> Json<Value> {
            if let Some(n) = f.left.lock().unwrap().as_mut() {
                if *n == 0 {
                    return Json(
                        json!({"base_resp": {"status_code": 2056, "status_msg": "usage limit exceeded"}}),
                    );
                }
                *n -= 1;
            }
            f.asked.lock().unwrap().push(body);
            let pcm: String = (0..12_000)
                .map(|i| {
                    let v = ((i as f64 * 0.05).sin() * 6000.0) as i16;
                    let [a, b] = v.to_le_bytes();
                    format!("{a:02x}{b:02x}")
                })
                .collect();
            // En-tête WAV : mono, 16 bits, 24 kHz.
            let head = "524946460000000057415645666d74201000000001000100c05d000080bb0000020010006461746100000100";
            Json(
                json!({"data": {"audio": format!("{head}{pcm}")}, "base_resp": {"status_code": 0}}),
            )
        }
        async fn quota() -> Json<Value> {
            Json(json!({"model_remains": [{
                "model_name": "general", "current_interval_used_percent": "100%", "remains_time": 3_600_000,
                "current_weekly_used_percent": "10%", "weekly_remains_time": 86_400_000
            }]}))
        }
        let app = Router::new()
            .route("/v1/t2a_v2", routing::post(speak))
            .route(
                "/backend/account/token_plan/remains_percent",
                routing::get(quota),
            )
            .with_state(self.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        url
    }
}

async fn setup_minimax(fake: &FakeMiniMax, key: bool) -> T {
    use basketland_server::settings;
    let t = setup().await;
    set_env("MINIMAX_API_URL", &fake.start().await);
    t.db.with(|c| {
        settings::setting_set(c, settings::keys::DUB_VOICE_MODE, Some("minimax"))?;
        settings::setting_set(
            c,
            settings::keys::MINIMAX_API_KEY,
            key.then_some("sk-0123456789abcdefghij"),
        )
    })
    .unwrap();
    t
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn voix_minimax_de_bout_en_bout_sans_moteur_local() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let fake = FakeMiniMax::default();
    let t = setup_minimax(&fake, true).await;
    let (r, _) = run(&t).await;
    unset_env("MINIMAX_API_URL");
    let r = r.unwrap();
    assert!(r.ok, "{r:?}");
    let m = t.dub.manifest(A);
    assert_eq!(m.status, "ready");
    assert_eq!(m.voices[0].1, "Commentateur 1 : voix MiniMax (homme)");
    // Ni processus Python, ni extrait des commentateurs, ni prise oubliée.
    assert!(!std::path::Path::new(&t.log).exists());
    let dir = basketland_server::media::dub::dub_dir(A);
    assert!(!dir.join("refs").exists() && !dir.join("prises").exists());
    let asked = fake.asked.lock().unwrap();
    assert!(!asked.is_empty());
    for a in asked.iter() {
        assert_eq!(a["language_boost"], "French");
        assert_eq!(a["voice_setting"]["emotion"], "happy");
    }
    assert!(asked
        .iter()
        .any(|a| a["voice_setting"]["voice_id"] == "English_PassionateWarrior"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quota_minimax_epuise_met_en_pause_puis_reprend_sans_repayer() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let fake = FakeMiniMax::default();
    let t = setup_minimax(&fake, true).await;
    *fake.left.lock().unwrap() = Some(1);
    assert!(t.dub.request(A).started);
    let waiting = |t: &T| {
        let m = t.dub.manifest(A);
        (m.status == "waiting").then_some(m.reason.unwrap_or_default())
    };
    let mut reason = None;
    for _ in 0..200 {
        reason = waiting(&t);
        if reason.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let reason = reason.expect("doublage en pause");
    assert!(
        reason.starts_with("quota MiniMax épuisé : reprise automatique"),
        "{reason}"
    );
    assert!(t.dub.record(A).is_none(), "une pause n'est pas un échec");
    // Quota revenu : une demande explicite reprend sans attendre l'heure.
    *fake.left.lock().unwrap() = None;
    assert!(t.dub.request(A).started);
    t.dub.idle().await;
    unset_env("MINIMAX_API_URL");
    assert_eq!(t.dub.manifest(A).status, "ready");
    let asked = fake.asked.lock().unwrap();
    let mut texts: Vec<String> = asked.iter().map(Value::to_string).collect();
    let n = texts.len();
    texts.sort();
    texts.dedup();
    assert_eq!(texts.len(), n, "une réplique a été payée deux fois");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn voix_minimax_sans_cle_explique_quoi_faire() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let fake = FakeMiniMax::default();
    let t = setup_minimax(&fake, false).await;
    let (r, _) = run(&t).await;
    unset_env("MINIMAX_API_URL");
    assert!(r.unwrap_err().contains("clé MiniMax absente"));
    assert!(fake.asked.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tronçon_retraduit_perd_son_doublage() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    inject_voice(&t);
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
    inject_references(t, GALLO, None);
}

fn inject_references(t: &T, phrase: &str, alternative: Option<&str>) {
    inject_turns(t, phrase, alternative, false);
}

fn inject_turns(t: &T, phrase: &str, alternative: Option<&str>, two: bool) {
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
    let words: Vec<&str> = phrase.split(' ').collect();
    let step = 7.0 / words.len() as f64;
    let tr = v["transcript"].as_object_mut().unwrap();
    let ws = tr["words"].as_array_mut().unwrap();
    ws.retain(|w| w["start"].as_f64().unwrap() < 9.9 || w["start"].as_f64().unwrap() > 17.2);
    for (i, w) in words.iter().enumerate() {
        let a = 10.0 + i as f64 * step;
        ws.push(serde_json::json!({ "word": format!(" {w}"), "start": a, "end": a + step * 0.9 }));
    }
    if let Some(other) = alternative {
        ws.retain(|w| !(29.7..=36.3).contains(&w["start"].as_f64().unwrap()));
        for (i, word) in other.split_whitespace().enumerate() {
            let a = 30.1 + i as f64 * 0.5;
            ws.push(serde_json::json!({ "word": format!(" {word}"), "start": a, "end": a + 0.45 }));
        }
    }
    ws.sort_by(|a, b| {
        a["start"]
            .as_f64()
            .unwrap()
            .total_cmp(&b["start"].as_f64().unwrap())
    });
    // Deux prises de parole, du même commentateur ou de deux présentateurs.
    let turns = [
        VoiceTurn {
            start: 9.9,
            end: 17.2,
            emb: vec![1.0, 0.0, 0.0, 0.0],
        },
        VoiceTurn {
            start: 30.0,
            end: 36.0,
            emb: if two {
                vec![0.0, 1.0, 0.0, 0.0]
            } else {
                vec![1.0, 0.02, 0.0, 0.0]
            },
        },
    ];
    tr.insert(
        "voices".into(),
        Value::Array(turns.iter().map(VoiceTurn::to_json).collect()),
    );
    std::fs::write(&file, serde_json::to_string(&v).unwrap()).unwrap();
    let mut reg = VoiceRegistry::default();
    let labels = reg.label_chunk(0, &turns);
    assert_eq!(labels, [Some(0), Some(u32::from(two))]);
    std::fs::write(
        dir.join("voices.json"),
        serde_json::to_string(&reg.to_json()).unwrap(),
    )
    .unwrap();
    // La première réplique (10 s) est dite par cette voix.
    t.db.with(|c| c.execute("UPDATE commentary_cues SET speaker = 0 WHERE match_id = ?1 AND start_ts BETWEEN 9 AND 18", [A]))
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deux_clones_suivent_les_interventions_meme_si_la_premiere_syllabe_manque() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    inject_turns(
        &t,
        GALLO,
        Some("He was wide open and needed just one more shot."),
        true,
    );
    t.db.with(|c| {
        c.execute("DELETE FROM commentary_cues WHERE match_id = ?1", [A])?;
        // Une seule des trois interventions du deuxième est bien étiquetée.
        c.execute(
            "INSERT INTO commentary_cues (match_id,seq,start_ts,end_ts,speech_end_ts,text_en,text_fr,untranslated,emphasis,speaker) VALUES
            (?1,100001,10,12,11.9,'Boston takes the lead.','Boston passe devant.',0,0,0),
            (?1,100002,29.7,31.8,31.5,'He was wide open.','Il était seul.',0,0,NULL),
            (?1,100003,32,33.8,33.6,'Look at the screen.','Regardez cet écran.',0,0,0),
            (?1,100004,34,36,35.9,'What a pass!','Quelle passe !',0,0,1),
            (?1,100005,44,46,45.9,'Timeout.','Temps mort.',0,0,0)", [A]
        )
    }).unwrap();
    set_env("FAKE_VOICE_BATCH", "yes");
    let result = run(&t).await.0.unwrap();
    assert!(result.ok, "{result:?}");
    let log = ops(&t.log);
    assert_eq!(log.iter().filter(|op| op["op"] == "voice").count(), 2);
    assert!(!log.iter().any(|op| op["op"] == "preset"));
    let keys: Vec<_> = log
        .iter()
        .filter_map(|op| op["lines"].as_array())
        .flatten()
        .map(|line| line["key"].as_str().unwrap())
        .collect();
    let first = format!("m{A}-s0");
    let second = format!("m{A}-s1");
    assert_eq!(keys, [&first, &second, &second, &second, &first]);
    let stats =
        t.db.with(|c| basketland_server::media::dub::recent_dub_runs(c, 1))
            .unwrap();
    assert_eq!(stats[0]["linesByVoice"], serde_json::json!({"0":2, "1":3}));

    // Une ancienne session avait dû emprunter la voix 0, faute d'extrait.
    // La reprise doit utiliser le deuxième clone désormais disponible.
    t.db.with(|c| {
        let track = basketland_server::dub_db::get_dub_track(c, A)?.unwrap();
        let mut state: Value = serde_json::from_str(&track.speakers).unwrap();
        state["voices"].as_object_mut().unwrap().remove("1");
        state["reuse"] = serde_json::json!({"1":0});
        c.execute(
            "UPDATE dub_tracks SET speakers = ?1 WHERE match_id = ?2",
            (state.to_string(), A),
        )?;
        basketland_server::commentary_db::set_commentary_cue_translation(
            c,
            A,
            100002,
            "Il est tout seul.",
        )
    })
    .unwrap();
    set_env("FAKE_VOICE_BATCH", "no");
    assert!(run(&t).await.0.unwrap().ok);
    let resumed = ops(&t.log);
    assert!(resumed[log.len()..]
        .iter()
        .any(|op| op["op"] == "synth" && op["key"] == second && op["text"] == "Il est tout seul."));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn une_etiquette_sans_extrait_reutilise_le_clone_du_match() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    inject_voice(&t);
    // Un deuxième numéro est apparu, sans extrait de parole isolé.
    let registry =
        basketland_server::media::commentary::work_dir(&ok_id(&t.db, A)).join("voices.json");
    let mut reg = VoiceRegistry::from_json(
        &serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap(),
    );
    let extra = VoiceTurn {
        start: 5.0,
        end: 14.0,
        emb: vec![0.0, 1.0, 0.0, 0.0],
    };
    assert_eq!(reg.label_chunk(1, &[extra]), [Some(1)]);
    std::fs::write(&registry, reg.to_json().to_string()).unwrap();
    t.db.with(|c| {
        c.execute(
            "UPDATE commentary_cues SET speaker = 1 WHERE match_id = ?1 AND start_ts >= 600",
            [A],
        )
    })
    .unwrap();
    // Le spectateur commence au milieu du match, avant de synthétiser la voix 0.
    set_env("FAKE_VOICE_BATCH", "yes");
    assert!(run_at(&t, 700.0).await.0.unwrap().ok);
    let first = ops(&t.log);
    assert!(
        !first.iter().any(|op| op["op"] == "preset"),
        "une voix standard a été ajoutée au clone"
    );
    let key = format!("m{A}-s0");
    let lines: Vec<_> = first
        .iter()
        .filter_map(|op| op["lines"].as_array())
        .flatten()
        .collect();
    assert!(lines.len() >= 5 && lines.iter().all(|l| l["key"] == key));
    // Le deuxième tronçon est corrigé, puis régénéré dans une nouvelle session.
    set_env("FAKE_VOICE_BATCH", "no");
    t.db.with(|c| {
        let seq = c.query_row(
            "SELECT MIN(seq) FROM commentary_cues WHERE match_id = ?1 AND start_ts >= 600",
            [A],
            |r| r.get(0),
        )?;
        basketland_server::commentary_db::set_commentary_cue_translation(
            c,
            A,
            seq,
            "Il remonte le ballon.",
        )
    })
    .unwrap();
    assert!(run(&t).await.0.unwrap().ok);
    let after = ops(&t.log);
    assert!(!after.iter().any(|op| op["op"] == "preset"));
    assert!(after[first.len()..].iter().any(|op| op["op"] == "synth"
        && op["key"] == key
        && op["text"] == "Il remonte le ballon."));
    let stats =
        t.db.with(|c| basketland_server::media::dub::recent_dub_runs(c, 5))
            .unwrap();
    assert_eq!(stats[0]["voicesCloned"], 1);
    assert_eq!(stats[0]["voicesPreset"], 0);

    // Ancienne piste mixte : la reprise ne doit pas recharger le timbre standard.
    t.db.with(|c| {
        let track = basketland_server::dub_db::get_dub_track(c, A)?.unwrap();
        let mut state: Value = serde_json::from_str(&track.speakers).unwrap();
        assert_eq!(state["reuse"]["1"], 0);
        state.as_object_mut().unwrap().remove("reuse");
        state["voices"]["1"] = serde_json::json!({"kind": "preset", "gender": "female"});
        c.execute(
            "UPDATE dub_tracks SET speakers = ?1 WHERE match_id = ?2",
            (state.to_string(), A),
        )?;
        let seq = c.query_row(
            "SELECT MIN(seq) FROM commentary_cues WHERE match_id = ?1 AND start_ts >= 600",
            [A],
            |r| r.get(0),
        )?;
        basketland_server::commentary_db::set_commentary_cue_translation(
            c,
            A,
            seq,
            "Il remonte la balle.",
        )
    })
    .unwrap();
    assert!(run(&t).await.0.unwrap().ok);
    let restored = ops(&t.log);
    assert!(!restored.iter().any(|op| op["op"] == "preset"));
    assert!(restored[after.len()..]
        .iter()
        .any(|op| op["op"] == "synth" && op["key"] == key && op["text"] == "Il remonte la balle."));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn extrait_inaccessible_conserve_la_relance_reseau() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let mut t = setup().await;
    inject_voice(&t);
    t.deps.extract = Arc::new(|_| Box::pin(async { Err("connexion interrompue".into()) }));
    let outcome = run(&t).await.0.unwrap();
    assert_eq!(
        outcome.kind,
        Some(basketland_server::media::dub::DubFailureKind::Reseau),
        "{outcome:?}"
    );
    assert!(outcome.reason.contains("connexion interrompue"));
    assert!(t.dub.manifest(A).chunks.is_empty());
    assert!(!ops(&t.log).iter().any(|op| op["op"] == "preset"));
}

const REPLY: &str = "Right. He was wide open and needed just one more shot.";

fn ajouter_reponse(t: &T, phrase: &str) {
    inject_turns(t, GALLO, Some(phrase), true);
    t.db.with(|c| c.execute(
        "INSERT INTO commentary_cues (match_id,seq,start_ts,end_ts,speech_end_ts,text_en,text_fr,untranslated,emphasis,speaker) VALUES
         (?1,199999,30,31,30.7,'Right.','Exactement.',0,0,1)", [A],
    )).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn une_coupure_reseau_pendant_le_second_clonage_ne_lui_donne_pas_la_premiere_voix() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let mut t = setup().await;
    ajouter_reponse(&t, REPLY);
    let extract = t.deps.extract.clone();
    t.deps.extract = Arc::new(move |r| {
        if (28.0..36.0).contains(&r.start) {
            Box::pin(async { Err("coupure".into()) })
        } else {
            extract(r)
        }
    });
    let outcome = run(&t).await.0.unwrap();
    assert_eq!(
        outcome.kind,
        Some(basketland_server::media::dub::DubFailureKind::Reseau)
    );
    let log = ops(&t.log);
    assert!(log.iter().any(|op| op["op"] == "voice"));
    assert!(!log
        .iter()
        .any(|op| op["op"] == "synth" || op["op"] == "preset"));
    assert!(t.dub.manifest(A).chunks.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn le_doublage_attend_un_extrait_pendant_la_traduction() {
    attendre_extrait(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn le_premier_clone_ne_remplace_pas_le_second_pendant_la_traduction() {
    attendre_extrait(true).await;
}

async fn attendre_extrait(second: bool) {
    use basketland_server::media::commentary::{CommentaryOutcome, EnqueueOptions};
    use tokio::sync::Notify;

    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    if second {
        ajouter_reponse(&t, "Right.");
    }
    let commentary = t.dub.commentary();
    let finish = Arc::new(Notify::new());
    let gate = finish.clone();
    commentary.set_runner(Some(Arc::new(move |_, _, _, _| {
        let gate = gate.clone();
        Box::pin(async move {
            gate.notified().await;
            Ok(CommentaryOutcome::ok("fait"))
        })
    })));
    assert!(
        commentary
            .enqueue(
                A,
                EnqueueOptions {
                    force: true,
                    ..Default::default()
                }
            )
            .started
    );
    let waiting = Arc::new(Notify::new());
    let progress = waiting.clone();
    let job = basketland_server::media::dub::DubJob { match_id: A };
    let ctl = DubControl::run_to_end();
    let dub = t.dub.run_dub(
        &job,
        Arc::new(move |p| {
            if p.step.as_deref() == Some("attente d’un extrait de voix exploitable") {
                progress.notify_one();
            }
        }),
        AbortSignal::new(),
        &t.deps,
        &ctl,
    );
    let publish = async {
        waiting.notified().await;
        assert!(t.dub.manifest(A).chunks.is_empty());
        if second {
            inject_turns(&t, GALLO, Some(REPLY), true);
        } else {
            inject_voice(&t);
        }
        finish.notify_one();
        commentary.idle().await;
    };
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        tokio::join!(dub, publish)
    })
    .await
    .unwrap();
    assert!(result.unwrap().ok);
    let log = ops(&t.log);
    assert!(log.iter().any(|op| op["op"] == "voice"));
    assert!(!log.iter().any(|op| op["op"] == "preset"));
    if second {
        assert!(log.iter().any(|op| op["op"] == "synth"
            && op["key"] == format!("m{A}-s1")
            && op["text"] == "Exactement."));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn une_reference_refusee_declenche_un_autre_extrait_sans_voix_standard() {
    if !ffmpeg_ok() || std::env::var("VOICE_REAL").is_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    for (alternative, rejected) in [
        ("He was wide open and needed just one more shot.", false),
        (
            "REFUS He was wide open and needed just one more shot.",
            true,
        ),
    ] {
        let t = setup().await;
        inject_references(&t, &format!("REFUS {GALLO}"), Some(alternative));
        let outcome = run(&t).await.0.unwrap();
        assert_eq!(outcome.ok, !rejected);
        if rejected {
            assert!(outcome.reason.contains("Aucune voix du match"));
            assert!(t.dub.manifest(A).chunks.is_empty());
            assert!(t.dub.commentary().ready(A));
        }
        let log = ops(&t.log);
        let voices: Vec<_> = log.iter().filter(|op| op["op"] == "voice").collect();
        assert_eq!(voices.len(), 2);
        assert!(voices[0]["text"].as_str().unwrap().starts_with("REFUS"));
        assert_eq!(voices[1]["text"], alternative);
        assert_eq!(voices[0]["key"], voices[1]["key"]);
        assert!(!log.iter().any(|op| op["op"] == "preset"));
        assert_eq!(
            basketland_server::media::dub::dub_dir(A)
                .join("refs/s0.ogg")
                .is_file(),
            !rejected
        );
    }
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
/// WHISPER_PYTHON=<python avec faster-whisper> VOICE_DEVICE=cpu MODELS_DIR=<dossier contenant voice/>
/// VOICE_SRC=<wav : Gallo à 33,3 – 40,3 s> cargo test --test dub vraie_voix -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "vrai worker de voix (Reverb-TTS sur CPU) : voir la doc du test"]
async fn vraie_voix_reverb_clone_et_m4a() {
    let _g = LOCK.lock().await;
    let src = std::env::var("VOICE_SRC").expect("VOICE_SRC (wav source)");
    assert!(std::env::var("VOICE_REAL").is_ok(), "VOICE_REAL=1 requis");
    // env_setup neutralise Whisper pendant la traduction simulée. La
    // vérification du timbre a ensuite besoin du vrai transcripteur.
    let check_python = std::env::var("WHISPER_PYTHON").ok();
    // Le temps 10 s du match = 33,3 s du fichier.
    let t = setup_with(Some((src, 23.3))).await;
    if let Some(python) = check_python {
        set_env("WHISPER_PYTHON", &python);
    }
    clone_flow(&t).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dossier_de_travail_d_un_match_double_garde_a_l_elagage() {
    if !ffmpeg_ok() {
        return;
    }
    let _g = LOCK.lock().await;
    let t = setup().await;
    inject_voice(&t);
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
