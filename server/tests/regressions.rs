//! Non-régressions portées de vitest (`vf-regression`, `review-regression`,
//! `sync-e2e`, cohérence de la vérité terrain de `real-frames`) avant le
//! retrait du code TypeScript du serveur.

use basketland_server::espn_events::{actor_from_text, parse_summary, PlayRow};
use basketland_server::media::ocr::{
    parse_scoreboard_text, scores_match_at, select_consistent_observations, ConsistencyOptions,
    ScorePoint,
};
use basketland_server::media::video_scan::FrameObservation;
use basketland_server::vf::{build_commentary, classify_play, Category};
use basketland_server::vf_sync::{apply_offsets, find_breaks, to_timed_plays, SyncSettings};
use serde_json::{json, Value};

fn fixture(name: &str) -> Value {
    let p = format!("{}/../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn play(
    seq: f64,
    text: &str,
    event_type: &str,
    period: f64,
    clock_sec: f64,
    scoring: f64,
) -> PlayRow {
    PlayRow {
        match_id: 1.0,
        seq,
        period,
        clock_display: "12:00".into(),
        clock_sec,
        // 2026-10-28T03:12:54Z + seq * 20 s
        wallclock: chrono::DateTime::from_timestamp(1_793_157_174 + (seq as i64) * 20, 0)
            .unwrap()
            .format("%Y-%m-%dT%H:%M:%S.000Z")
            .to_string(),
        event_type: event_type.into(),
        text_en: text.into(),
        // ESPN ne renseigne pas `participants` pour les lancers francs.
        actor: actor_from_text(text),
        team_abbr: "BOS".into(),
        home_score: Some(0.0),
        away_score: Some(0.0),
        scoring,
        is_key: 1.0,
        score_value: None,
        participants: None,
    }
}

fn fin() -> PlayRow {
    play(99.0, "End of Game", "End of Game", 4.0, 0.0, 0.0)
}

fn seqs_uniques(plays: &[PlayRow]) {
    let lines = build_commentary(plays, "BOS", "DEN");
    let mut seqs: Vec<f64> = lines.iter().map(|l| l.seq).collect();
    let n = seqs.len();
    seqs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    seqs.dedup();
    assert_eq!(seqs.len(), n, "seq dupliqué (contrainte UNIQUE en base)");
}

#[test]
fn banniere_de_coup_d_envoi_sans_seq_en_double() {
    // 1re action : début de période, tir, ou entre-deux.
    seqs_uniques(&[
        play(
            1.0,
            "Start of the 1st Quarter",
            "Start Period",
            1.0,
            719.0,
            0.0,
        ),
        play(
            2.0,
            "Jayson Tatum makes 24-foot three point jump shot",
            "Jump Shot",
            1.0,
            718.0,
            1.0,
        ),
        fin(),
    ]);
    seqs_uniques(&[
        play(
            1.0,
            "Jayson Tatum makes 24-foot three point jump shot",
            "Jump Shot",
            1.0,
            719.0,
            1.0,
        ),
        fin(),
    ]);
    seqs_uniques(&[
        play(
            1.0,
            "Jayson Tatum vs. Nikola Jokic",
            "Jump Ball",
            1.0,
            719.0,
            0.0,
        ),
        fin(),
    ]);
}

fn ft(seq: f64, n: u8) -> PlayRow {
    let mut p = play(
        seq,
        &format!("Jayson Tatum makes free throw {n} of 2"),
        "Free Throw",
        1.0,
        700.0 - seq,
        1.0,
    );
    p.actor = "Jayson Tatum".into();
    p
}

#[test]
fn serie_de_lancers_francs_commentee_une_fois() {
    let compte = |plays: &[PlayRow]| {
        let lines = build_commentary(plays, "BOS", "DEN");
        let l: Vec<_> = lines
            .iter()
            .filter(|l| l.text_fr.to_lowercase().contains("lancer"))
            .map(|l| l.text_fr.clone())
            .collect();
        l
    };
    // Avec un remplacement intercalé.
    let sub = play(
        2.0,
        "Payton Pritchard enters the game",
        "Substitution",
        1.0,
        699.0,
        0.0,
    );
    let l = compte(&[ft(1.0, 1), sub, ft(3.0, 2), fin()]);
    assert_eq!(l.len(), 1, "{l:?}");
    assert!(l[0].contains("2/2"), "{l:?}");
    // Série contiguë.
    let l = compte(&[ft(1.0, 1), ft(2.0, 2), fin()]);
    assert_eq!(l.len(), 1, "{l:?}");
}

#[test]
fn sens_du_decalage_vf() {
    let s = |g: f64, q: Value| SyncSettings {
        global_offset: g,
        quarter_offsets: q,
    };
    // Offset positif : video_ts plus grand, la VF apparaît plus tard.
    assert_eq!(apply_offsets(1000.0, 1.0, &s(0.0, json!({}))), 1000.0);
    assert_eq!(apply_offsets(1000.0, 1.0, &s(5.0, json!({}))), 1005.0);
    assert_eq!(apply_offsets(1000.0, 1.0, &s(-5.0, json!({}))), 995.0);
    assert_eq!(
        apply_offsets(1000.0, 2.0, &s(0.0, json!({"2": -10}))),
        990.0
    );
    assert_eq!(
        apply_offsets(1000.0, 2.0, &s(0.0, json!({"2": 10}))),
        1010.0
    );
}

#[test]
fn fin_de_match_espn_reconnue() {
    assert_eq!(classify_play("End Game", "", false), Category::GameEnd);
    assert_eq!(classify_play("End of Game", "", false), Category::GameEnd);
    let summary = fixture("espn-summary-401909880.json");
    let plays = summary["plays"].as_array().unwrap();
    let type_text = |p: &Value| p["type"]["text"].as_str().unwrap_or("").to_lowercase();
    let end = plays
        .iter()
        .find(|p| type_text(p).contains("end game"))
        .expect("la fixture doit contenir un événement de fin de match");
    assert_eq!(
        classify_play(
            end["type"]["text"].as_str().unwrap_or(""),
            end["text"].as_str().unwrap_or(""),
            false
        ),
        Category::GameEnd
    );
    // La recherche naïve qui échouait reste inefficace (ESPN écrit « End Game »).
    assert!(!plays.iter().any(|p| type_text(p).contains("end of game")));
}

#[test]
fn chaine_ocr_vers_ancres_sur_match_reel() {
    let summary = parse_summary(&fixture("espn-summary-401909880.json"), 401909880.0, "nba");
    let tp = to_timed_plays(
        summary
            .plays
            .iter()
            .map(|p| (p.seq, p.period, p.clock_sec, p.wallclock.as_str())),
    );
    let breaks = find_breaks(&tp);
    assert!(!breaks.is_empty(), "un match réel contient des temps morts");

    let r = parse_scoreboard_text("N 1:24 6 1 2ND24 TN 157 SR").expect("lecture");
    assert_eq!(r.period, Some(2.0));
    assert_eq!(r.clock_sec, 84.0);

    let ob = |t: f64, p: Option<f64>, c: f64| FrameObservation {
        video_ts: t,
        period: p,
        clock_sec: c,
        scores: None,
    };
    let obs = [
        ob(600.0, None, 662.0),
        ob(3600.0, Some(2.0), 84.0),
        ob(5400.0, None, 225.0),
        ob(7000.0, Some(4.0), 229.0),
    ];
    let o = ConsistencyOptions::default();
    let anchors = select_consistent_observations(&obs, &tp, &breaks, &o);
    assert!(!anchors.is_empty());
    for w in anchors.windows(2) {
        assert!(w[1].video > w[0].video && w[1].wall > w[0].wall);
    }
    let periods: Vec<f64> = anchors.iter().map(|a| a.period).collect();
    assert!(
        periods.contains(&2.0) && periods.contains(&4.0),
        "{periods:?}"
    );
    let a = anchors
        .iter()
        .find(|a| a.video == 3600.0)
        .expect("ancre 3600");
    assert_eq!((a.period, a.clock_sec), (2.0, 84.0));
    let espn = summary
        .plays
        .iter()
        .find(|p| p.period == 2.0 && p.clock_sec == 84.0)
        .expect("action ESPN 2e période 1:24");
    let wall = chrono::DateTime::parse_from_rfc3339(&espn.wallclock)
        .unwrap()
        .timestamp() as f64;
    assert!((a.wall - wall).abs() < 60.0);
    // Déterminisme.
    let again = select_consistent_observations(&obs, &tp, &breaks, &o);
    assert_eq!(
        anchors
            .iter()
            .map(|a| (a.video, a.wall))
            .collect::<Vec<_>>(),
        again.iter().map(|a| (a.video, a.wall)).collect::<Vec<_>>()
    );
}

#[test]
fn verite_terrain_des_vraies_images_coherente_avec_le_play_by_play() {
    let dir = "real-frames";
    let truth = fixture(&format!("{dir}/truth.json"));
    let pbp = fixture(&format!("{dir}/pbp.json"));
    for m in ["nybos", "memgs", "denokc"] {
        let tl: Vec<ScorePoint> = pbp[m]["plays"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| !p[3].is_null())
            .map(|p| ScorePoint {
                period: p[1].as_f64().unwrap(),
                clock_sec: p[2].as_f64().unwrap(),
                home: p[3].as_f64().unwrap(),
                away: p[4].as_f64().unwrap(),
            })
            .collect();
        for (key, t) in truth[m].as_object().unwrap() {
            if t.is_null() || t["home"].is_null() || (m == "denokc" && key == "t5300") {
                continue; // bandeau en retard sur ESPN
            }
            assert!(
                scores_match_at(
                    &[t["away"].as_f64().unwrap(), t["home"].as_f64().unwrap()],
                    &tl,
                    t["period"].as_f64().unwrap(),
                    t["clock"].as_f64().unwrap(),
                    45.0,
                    10.0
                ),
                "{m} {key}"
            );
        }
    }
}
