//! État partagé du serveur et informations sur l'environnement.

use crate::db::Db;
use crate::media::analysis::{Analysis, AnalysisDeps, AnalysisOptions};
use crate::media::commentary::Commentary;
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};

/// Files médias (étapes 6b et 7) : traduction des commentaires et analyse
/// vidéo. Une seule instance par processus, partagée par `Clone` ; les deux
/// partagent la table des spectateurs et l'horloge de la traduction.
#[derive(Clone)]
pub struct Media {
    pub commentary: Commentary,
    pub analysis: Analysis,
}

impl Media {
    /// Services de production (proxy vidéo `video` pour lire les flux).
    pub fn new(db: Db, video: crate::video::Video) -> Self {
        let commentary = Commentary::new(db.clone(), video.clone());
        let analysis = Analysis::with_options(
            db.clone(),
            AnalysisDeps::defaults(db, video),
            AnalysisOptions::shared_with(&commentary),
        );
        Media::wire(commentary, analysis)
    }

    /// Services donnés (tests).
    pub fn wire(commentary: Commentary, analysis: Analysis) -> Self {
        // Les analyses de fond attendent la fin d'une traduction : ffmpeg et
        // Tesseract à côté de Whisper et d'Ollama, c'est la mémoire du NAS qui
        // sature. Par référence faible : pas de cycle d'Arc.
        let c = Arc::downgrade(&commentary.0);
        analysis.set_gpu_reserved(Some(Arc::new(move || {
            c.upgrade()
                .is_some_and(|i| Commentary(i).running_match_id().is_some())
        })));
        Media {
            commentary,
            analysis,
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    /// Proxy vidéo ok.ru (caches de flux, playlists et segments).
    pub video: crate::video::Video,
    /// Recherche des replays basketball-video (cache des listes, recherches en vol).
    pub replays: crate::replay::Replays,
    /// Files de traduction et d'analyse.
    pub media: Media,
    /// Export statique de l'interface (`BL_STATIC_DIR`, obligatoire au
    /// démarrage du binaire) ; `None` seulement dans les tests.
    pub static_dir: Option<std::path::PathBuf>,
}

impl AppState {
    /// État complet ; la recherche des replays passe par le client du proxy vidéo.
    pub fn new(db: Db, video: crate::video::Video) -> Self {
        let media = Media::new(db.clone(), video.clone());
        AppState::with_media(db, video, media)
    }

    /// État complet aux files médias données (tests).
    pub fn with_media(db: Db, video: crate::video::Video, media: Media) -> Self {
        let replays = crate::replay::Replays::new(crate::bv::Bv::new(video.clone()));
        AppState {
            db,
            video,
            replays,
            media,
            static_dir: static_dir_from_env(),
        }
    }
}

/// `BL_STATIC_DIR` (non vide) : dossier de l'export statique de l'interface.
pub fn static_dir_from_env() -> Option<std::path::PathBuf> {
    std::env::var("BL_STATIC_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .map(std::path::PathBuf::from)
}

/// ffmpeg présent sur le serveur (vérifié une fois, comme `ffmpegAvailable`).
pub fn ffmpeg_available() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| {
        let bin = std::env::var("FFMPEG_PATH")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ffmpeg".into());
        Command::new(bin)
            .arg("-version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    })
}

