//! Banc de traduction rejouable :
//!
//! ```text
//! docker exec basketland basketland-server bench translate [--models a,b,c] [--details] [--seed 42] [--corpus validation|fichier.json]
//! ```
//!
//! Traduit les phrases de `server/bench/translate_phrases.json` (commentaire
//! NBA écrit pour le banc, effectif du match fourni) avec chaque modèle
//! embarqué (Ollama), par le même chemin que les matchs (`translate_batch`,
//! mêmes réglages : prompt, lots, requêtes en parallèle), puis affiche un
//! tableau : phrases/s, jetons/s, sorties invalides, noms propres gardés.
//! Sans `--models` : le modèle de traduction configuré. Un modèle absent est
//! téléchargé (plusieurs Go). À lancer quand aucune traduction ne tourne :
//! le banc partage le GPU avec elle.
//!
//! Codes de sortie : 0 fait, 1 erreur, 2 usage.

use crate::media::commentary_ai::{
    self as ai, CommentaryConfig, ServiceMode, TranslateContext, TranslateEngine, TranslateLine,
    TranslateProvider, TranslateStats, TranslatedLine,
};
use crate::media::local_ai::{self, OllamaSession};
use crate::media::roster_names::{roster_index, roster_names_in, RosterIndex};
use crate::settings::Settings;
use futures_util::StreamExt;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Instant;

const USAGE: &str =
    "Usage : basketland-server bench translate [--models modele1,modele2,…] [--details] [--seed 42] [--corpus validation|fichier.json]";

/// Phrases du banc (gardées dans le binaire : rien à monter dans le conteneur).
const PHRASES: &str = include_str!("../bench/translate_phrases.json");
const VALIDATION: &str = include_str!("../bench/translate_validation.json");

#[derive(Deserialize)]
struct Bench {
    #[serde(rename = "match")]
    match_label: String,
    roster: Vec<String>,
    phrases: Vec<String>,
}

/// Une ligne du tableau.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub model: String,
    pub phrases: usize,
    pub seconds: f64,
    pub tokens_per_sec: Option<f64>,
    /// Sorties vides, avec des mots anglais restés, trop longues (bavardes) ou
    /// marquées non traduites.
    pub invalid: usize,
    /// Phrases citant au moins un joueur de l'effectif, et celles qui gardent
    /// tous ces noms.
    pub with_names: usize,
    pub names_kept: usize,
    /// Erreur du modèle (téléchargement, serveur) : pas de mesure.
    pub error: Option<String>,
}

/// Compte les sorties invalides et les noms gardés (`out` dans l'ordre des phrases).
pub fn score(
    model: &str,
    phrases: &[String],
    out: &[TranslatedLine],
    roster: &RosterIndex,
    seconds: f64,
    tokens_per_sec: Option<f64>,
) -> Row {
    let mut row = Row {
        model: model.into(),
        phrases: phrases.len(),
        seconds,
        tokens_per_sec,
        invalid: 0,
        with_names: 0,
        names_kept: 0,
        error: None,
    };
    for (i, en) in phrases.iter().enumerate() {
        let fr = out
            .iter()
            .find(|l| l.i == i as i64)
            .filter(|l| !l.untranslated);
        let fr = fr.map(|l| l.fr.as_str());
        let names = roster_names_in(en, roster);
        if !ai::valid_translation(en, fr) || fr.is_some_and(|f| !ai::facts_kept(en, f, &names)) {
            row.invalid += 1;
        }
        if !names.is_empty() {
            row.with_names += 1;
            if fr.is_some_and(|f| ai::names_kept(en, f, Some(roster))) {
                row.names_kept += 1;
            }
        }
    }
    row
}

fn pct(n: usize, of: usize) -> String {
    if of == 0 {
        "—".into()
    } else {
        format!("{:.0} %", n as f64 * 100.0 / of as f64)
    }
}

/// Tableau en texte, une ligne par modèle.
pub fn table(rows: &[Row]) -> String {
    let head = [
        "modèle",
        "phrases/s",
        "jetons/s",
        "invalides",
        "noms gardés",
    ];
    let cells: Vec<[String; 5]> = rows
        .iter()
        .map(|r| match &r.error {
            Some(e) => [
                r.model.clone(),
                format!("erreur : {e}"),
                String::new(),
                String::new(),
                String::new(),
            ],
            None => [
                r.model.clone(),
                if r.seconds > 0.0 {
                    format!("{:.2}", r.phrases as f64 / r.seconds)
                } else {
                    "—".into()
                },
                r.tokens_per_sec.map_or("—".into(), |t| format!("{t:.0}")),
                format!(
                    "{} ({}/{})",
                    pct(r.invalid, r.phrases),
                    r.invalid,
                    r.phrases
                ),
                format!(
                    "{} ({}/{})",
                    pct(r.names_kept, r.with_names),
                    r.names_kept,
                    r.with_names
                ),
            ],
        })
        .collect();
    let width = |k: usize| {
        cells
            .iter()
            .map(|c| c[k].chars().count())
            .chain([head[k].chars().count()])
            .max()
            .unwrap_or(0)
    };
    let w: Vec<usize> = (0..5).map(width).collect();
    let line = |c: &[String]| {
        c.iter()
            .enumerate()
            .map(|(k, s)| format!("{s:<w$}", w = w[k]))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };
    let mut out = vec![
        line(&head.map(String::from)),
        line(&w.iter().map(|n| "-".repeat(*n)).collect::<Vec<_>>()),
    ];
    out.extend(cells.iter().map(|c| line(c)));
    out.join("\n")
}

#[derive(Debug, Default, PartialEq)]
struct Options {
    models: Option<Vec<String>>,
    details: bool,
    seed: Option<u32>,
    corpus: Option<String>,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--details" {
            options.details = true;
            continue;
        }
        let (key, value) = a.split_once('=').map_or_else(
            || (a.as_str(), it.next().map(String::as_str)),
            |(k, v)| (k, Some(v)),
        );
        let value = value
            .filter(|v| !v.is_empty() && !v.starts_with("--"))
            .ok_or(USAGE)?;
        match key {
            "--models" => {
                let models: Vec<_> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned)
                    .collect();
                if models.is_empty() {
                    return Err(USAGE.into());
                }
                options.models = Some(models);
            }
            "--corpus" => options.corpus = Some(value.to_owned()),
            "--seed" => options.seed = Some(value.parse().map_err(|_| USAGE)?),
            _ => return Err(USAGE.into()),
        }
    }
    Ok(options)
}

/// Réglages enregistrés (base en lecture seule), sinon les valeurs par défaut.
fn load_settings() -> Settings {
    let db = crate::db::default_db_path();
    rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .ok()
        .and_then(|c| Settings::load(&c).ok())
        .unwrap_or_else(|| {
            eprintln!(
                "Réglages illisibles ({}) : modèle de TRANSLATE_MODEL ou par défaut ; lancer avec `docker exec -u node` ou passer --models.",
                db.display()
            );
            Settings::from_pairs([])
        })
}

/// Configuration d'un modèle embarqué : celle des matchs, modèle imposé.
fn config_for(base: &CommentaryConfig, model: &str) -> CommentaryConfig {
    let mut cfg = base.clone();
    cfg.translate_model = model.into();
    cfg.translate_engine = ai::engine_for(model, std::env::var("TRANSLATE_ENGINE").ok().as_deref());
    if cfg.translate_provider != TranslateProvider::Ollama {
        // MiniMax ou OpenAI configurés : le banc mesure l'Ollama embarqué.
        cfg.translate_provider = TranslateProvider::Ollama;
        cfg.translate_mode = ServiceMode::Embedded;
        cfg.translate_url = format!("{}/v1", local_ai::embedded_ollama_url());
        cfg.translate_api_key = String::new();
        cfg.repair_model = None;
    }
    cfg
}

async fn bench_model(
    bench: &Bench,
    roster: &RosterIndex,
    cfg: &CommentaryConfig,
    ollama: Option<&OllamaSession>,
    options: &Options,
) -> Row {
    let model = cfg.translate_model.as_str();
    let fail = |e: String| Row {
        model: model.into(),
        phrases: bench.phrases.len(),
        seconds: 0.0,
        tokens_per_sec: None,
        invalid: 0,
        with_names: 0,
        names_kept: 0,
        error: Some(crate::js::slice_utf16(e.lines().next().unwrap_or(""), 160)),
    };
    if let Some(s) = ollama {
        if let Err(e) = s.ensure_model(model, None, None).await {
            return fail(e);
        }
        s.warm(model, None).await;
        s.log_gpu_usage(model).await;
    }
    let stats = Arc::new(TranslateStats::default());
    let o = TranslateContext {
        mt_seed: options.seed,
        stats: Some(stats.clone()),
        match_label: Some(bench.match_label.clone()),
        roster: Some(roster.clone()),
        ..Default::default()
    };
    let lines: Vec<TranslateLine> = bench
        .phrases
        .iter()
        .enumerate()
        .map(|(i, en)| TranslateLine {
            i: i as i64,
            en: en.clone(),
            strong: false,
        })
        .collect();
    // Comme un match : moteur `Mt` = une phrase par requête, `parallel` à la
    // fois (dans translate_batch) ; moteur `Chat` = lots de `batch` lignes,
    // `parallel` lots à la fois, avec les deux lignes précédentes pour le sens.
    // Moteur `Mt` : une phrase par lot, pour qu'un délai dépassé ne coûte
    // que sa phrase (comptée invalide) et pas toute la ligne du modèle.
    let lots: Vec<&[TranslateLine]> = if cfg.translate_engine == TranslateEngine::Mt {
        lines.chunks(1).collect()
    } else {
        lines.chunks(cfg.batch.max(1)).collect()
    };
    let started = Instant::now();
    let results: Vec<_> = futures_util::stream::iter(lots.into_iter().map(|lot| {
        let first = lot.first().map_or(0, |l| l.i as usize);
        let context: Vec<String> = bench.phrases[first.saturating_sub(2)..first].to_vec();
        let o = o.clone();
        async move { ai::translate_batch(lot, &context, cfg, &o).await }
    }))
    .buffer_unordered(cfg.parallel.max(1))
    .collect()
    .await;
    let seconds = started.elapsed().as_secs_f64();
    let lots_total = results.len();
    let mut out = Vec::new();
    let mut first_err = None;
    let mut failed = 0;
    for r in results {
        match r {
            Ok(v) => out.extend(v),
            Err(e) => {
                failed += 1;
                first_err.get_or_insert_with(|| e.to_string());
            }
        }
    }
    if failed == lots_total {
        return fail(first_err.unwrap_or_default());
    }
    if let Some(e) = first_err {
        eprintln!("{model} : {failed} lot(s) sur {lots_total} en erreur (phrases comptées invalides) : {e}");
    }
    if options.details {
        // Montrer aussi ce que les compteurs ignorent (sens, registre, rythme).
        // L'ordre des réponses concurrentes ne doit pas changer la comparaison.
        for (i, en) in bench.phrases.iter().enumerate() {
            let fr = out.iter().find(|l| l.i == i as i64 && !l.untranslated);
            println!(
                "{:>3}  {}",
                i + 1,
                serde_json::json!({"en": en, "fr": fr.map(|l| &l.fr)})
            );
        }
        println!("[banc] {}", stats.to_json());
    }
    score(
        model,
        &bench.phrases,
        &out,
        roster,
        seconds,
        stats.tokens_per_sec(),
    )
}

/// `basketland-server bench <…>` ; code de sortie.
pub async fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("translate") {
        eprintln!("{USAGE}");
        return 2;
    }
    let options = match parse_options(&args[1..]) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    // `docker exec` tourne en root : les modèles téléchargés doivent rester
    // au propriétaire du volume (comme reset-password).
    if let Err(e) = crate::reset_password::drop_root(&local_ai::models_dir()) {
        eprintln!("[banc] {e}");
        return 1;
    }
    let file;
    let source = match options.corpus.as_deref() {
        None => PHRASES,
        Some("validation") => VALIDATION,
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => {
                file = text;
                &file
            }
            Err(e) => {
                eprintln!("[banc] lecture du corpus impossible : {e}");
                return 1;
            }
        },
    };
    let bench = match serde_json::from_str::<Bench>(source) {
        Ok(b) if b.phrases.is_empty() || b.phrases.iter().any(|p| p.trim().is_empty()) => {
            eprintln!("[banc] corpus ou phrase vide");
            return 1;
        }
        Ok(b) => b,
        Err(e) => {
            eprintln!("[banc] phrases illisibles : {e}");
            return 1;
        }
    };
    let base = ai::commentary_config(&load_settings());
    let models = options
        .models
        .clone()
        .unwrap_or_else(|| vec![base.translate_model.clone()]);
    let roster = roster_index(&bench.roster);
    let cfgs: Vec<CommentaryConfig> = models.iter().map(|m| config_for(&base, m)).collect();
    let embedded = cfgs
        .iter()
        .any(|c| c.translate_mode == ServiceMode::Embedded);
    let ollama = if embedded {
        match OllamaSession::open(None).await {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("[banc] Ollama indisponible : {e}");
                return 1;
            }
        }
    } else {
        None
    };
    println!(
        "[banc] {} phrases ({}), {} modèle(s)",
        bench.phrases.len(),
        bench.match_label,
        cfgs.len()
    );
    let mut rows = Vec::new();
    for cfg in &cfgs {
        println!("[banc] {} …", cfg.translate_model);
        rows.push(bench_model(&bench, &roster, cfg, ollama.as_ref(), &options).await);
    }
    if let Some(s) = &ollama {
        s.close().await;
    }
    println!("\n{}", table(&rows));
    i32::from(rows.iter().any(|r| r.error.is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(i: i64, fr: &str) -> TranslatedLine {
        TranslatedLine {
            i,
            fr: fr.into(),
            untranslated: false,
        }
    }

    #[test]
    fn phrases_du_banc_lisibles() {
        let b: Bench = serde_json::from_str(PHRASES).unwrap();
        let validation: Bench = serde_json::from_str(VALIDATION).unwrap();
        assert!(validation.phrases.len() >= 30 && validation.roster.len() >= 10);
        assert_ne!(b.match_label, validation.match_label);
        assert!(validation.phrases.iter().all(|p| !p.trim().is_empty()));
        assert!(b.phrases.len() >= 30 && b.roster.len() >= 10);
        let r = roster_index(&b.roster);
        // La plupart des phrases citent un joueur : la colonne des noms compte.
        assert!(
            b.phrases
                .iter()
                .filter(|p| !roster_names_in(p, &r).is_empty())
                .count()
                >= 25
        );
    }

    #[test]
    fn deux_stats_inversees_comptent_meme_si_les_noms_sont_presents() {
        let roster = roster_index(&["LeBron James", "Austin Reaves"]);
        let phrases = ["James has 11 rebounds, Reaves has 6 rebounds.".to_owned()];
        let out = [line(0, "James a 6 rebonds, Reaves a 11 rebonds.")];
        let r = score("m", &phrases, &out, &roster, 1.0, None);
        assert_eq!((r.invalid, r.names_kept), (1, 1));
    }

    #[test]
    fn mesures_et_tableau() {
        let roster = roster_index(&["Derrick White", "Nikola Jokic"]);
        let phrases: Vec<String> = [
            "And White picks his pocket, he's off to the races.",
            "Jokic with the no-look pass!",
            "That's his fourth three of the night, and the crowd is going crazy.",
            "Shot clock winding down.",
        ]
        .map(String::from)
        .to_vec();
        let out = vec![
            line(
                0,
                "Et Blanc lui pique le ballon, il file seul vers le panier.",
            ),
            line(1, "Jokic avec la passe aveugle !"),
            // Restée en anglais : invalide.
            line(
                2,
                "That's his fourth three of the night, and the crowd is going crazy.",
            ),
            // Ligne 3 absente : invalide.
        ];
        let r = score("m", &phrases, &out, &roster, 2.0, Some(41.6));
        assert_eq!((r.invalid, r.with_names, r.names_kept), (2, 2, 1));
        let t = table(&[
            r,
            Row {
                model: "absent".into(),
                phrases: 4,
                seconds: 0.0,
                tokens_per_sec: None,
                invalid: 0,
                with_names: 0,
                names_kept: 0,
                error: Some("modèle introuvable".into()),
            },
        ]);
        let lines: Vec<&str> = t.lines().collect();
        assert!(
            lines[0].starts_with("modèle  ") && lines[0].ends_with("noms gardés"),
            "{t}"
        );
        assert!(lines[2].contains("2.00") && lines[2].contains("42"), "{t}");
        assert!(
            lines[2].contains("50 % (2/4)") && lines[2].ends_with("50 % (1/2)"),
            "{t}"
        );
        assert!(lines[3].contains("erreur : modèle introuvable"), "{t}");
    }

    #[test]
    fn options() {
        let parse =
            |v: &[&str]| parse_options(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let a = |v: &[&str]| parse(v).map(|p| p.models);
        assert_eq!(a(&[]), Ok(None));
        assert_eq!(
            a(&["--models", "a, b,,c"]),
            Ok(Some(vec!["a".into(), "b".into(), "c".into()]))
        );
        assert_eq!(a(&["--models=x"]), Ok(Some(vec!["x".into()])));
        assert!(a(&["--models"]).is_err() && a(&["--models", ","]).is_err() && a(&["-x"]).is_err());
        let p = parse(&["--seed=42", "--corpus", "vf.json", "--details"]).unwrap();
        assert!(p.details);
        assert_eq!(p.seed, Some(42));
        assert_eq!(p.corpus.as_deref(), Some("vf.json"));
        assert!(parse(&["--models", "--details"]).is_err());
        assert!(parse(&["--seed=-1"]).is_err());
    }
}
