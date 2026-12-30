//! Voix MiniMax du doublage : synthèse en ligne, avec les voix du catalogue.
//!
//! Choix explicite « Voix MiniMax » des Paramètres. Seul le texte français des
//! répliques est envoyé, jamais le son du match. Le forfait MiniMax compte la
//! voix dans un quota (par tranche de 5 h et par semaine) : quand il est
//! épuisé, [`VoiceError::Quota`] donne l'attente et le doublage reprend seul.
//!
//! Chaque prise est gardée jusqu'à la publication de son tronçon : un travail
//! interrompu (GPU, lecture, quota) ne paie pas deux fois la même réplique.

use super::abort::{wait_aborted, AbortSignal};
use super::dub::DUB_SAMPLE_RATE;
use super::voice_ai::VoiceError;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MODEL: &str = "speech-2.8-hd";
/// Requêtes simultanées : une réplique prend plusieurs secondes.
pub(crate) const PARALLEL: usize = 4;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
/// Attentes avant les nouveaux essais (débit dépassé, panne passagère), en secondes :
/// plus d'une minute en tout, le débit du forfait est compté par minute.
const RETRY_SEC: [u64; 5] = [3, 8, 15, 30, 30];
/// Attente quand MiniMax ne dit pas quand le quota revient.
const QUOTA_DEFAULT_SEC: u64 = 30 * 60;
/// Niveau moyen de la parole (dBFS) : -19,5 LUFS mesurés, comme les voix Reverb.
const SPEECH_DB: f64 = -18.5;
const PEAK_MAX_DB: f64 = -2.0;
const SR: f64 = DUB_SAMPLE_RATE as f64;

/// Voix du catalogue attribuée à un commentateur.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Casting {
    pub id: &'static str,
    pub gender: &'static str,
    intensity: i64,
    /// Point final lu comme une exclamation.
    shout: bool,
}

/// Du commentateur principal au quatrième. Les deux premières voix et leurs
/// réglages sont ceux de l'extrait choisi par Michael (2026-12-27).
pub const CAST: [Casting; 4] = [
    Casting {
        id: "English_PassionateWarrior",
        gender: "male",
        intensity: -30,
        shout: true,
    },
    Casting {
        id: "French_CasualMan",
        gender: "male",
        intensity: -20,
        shout: false,
    },
    Casting {
        id: "French_Female_News Anchor",
        gender: "female",
        intensity: -20,
        shout: false,
    },
    Casting {
        id: "French_Male_Speech_New",
        gender: "male",
        intensity: -20,
        shout: false,
    },
];

impl Casting {
    pub fn of(speaker: u32) -> &'static Casting {
        &CAST[speaker as usize % CAST.len()]
    }

    fn line(&self, text: &str) -> String {
        let text = text.trim();
        match text.strip_suffix('.') {
            Some(t) if self.shout && !t.ends_with('.') => format!("{t} !"),
            _ => text.to_string(),
        }
    }

    fn request(&self, text: &str) -> Value {
        json!({
            "model": MODEL,
            "text": self.line(text),
            "stream": false,
            "language_boost": "French",
            "output_format": "hex",
            "voice_setting": { "voice_id": self.id, "speed": 1.05, "vol": 1.0, "pitch": 0, "emotion": "happy" },
            "voice_modify": { "intensity": self.intensity },
            "audio_setting": { "sample_rate": DUB_SAMPLE_RATE, "format": "wav", "channel": 1 },
        })
    }
}

/// Ce qu'il faut faire d'une réponse en erreur.
#[derive(Debug, PartialEq)]
enum Refusal {
    Retry(String),
    Quota,
    /// Clé, solde ou forfait : aucune réplique ne passera.
    Account(String),
    /// Cette réplique seulement.
    Line(String),
}

fn refusal(http: u16, body: &Value) -> Option<Refusal> {
    let base = &body["base_resp"];
    let code = base["status_code"].as_i64().unwrap_or(0);
    let said = base["status_msg"].as_str().unwrap_or("");
    if http == 200 && code == 0 {
        return None;
    }
    let text = format!(
        "MiniMax : erreur {} {said}",
        if code != 0 { code } else { http as i64 }
    );
    Some(match (http, code) {
        (_, 2056) => Refusal::Quota,
        _ if said.to_lowercase().contains("usage limit") => Refusal::Quota,
        (_, 1004 | 2049) | (401 | 403, _) => {
            Refusal::Account("clé MiniMax refusée : vérifiez-la dans les Paramètres".into())
        }
        (_, 1008) => Refusal::Account("solde MiniMax insuffisant".into()),
        (_, 2061) => Refusal::Account("le forfait MiniMax ne comprend pas cette voix".into()),
        (_, 1000 | 1001 | 1002 | 1013 | 1024 | 1033 | 1039 | 2062) | (429 | 500..=599, _) => {
            Refusal::Retry(text)
        }
        _ => Refusal::Line(text),
    })
}

/// Secondes avant le retour du quota, d'après `token_plan/remains_percent`.
/// `None` : quota pas épuisé (ou réponse illisible).
fn exhausted_for(body: &Value) -> Option<u64> {
    let plan = body["model_remains"]
        .as_array()?
        .iter()
        .find(|m| m["model_name"] == "general")?;
    let full = |k: &str| {
        plan[k]
            .as_str()
            .and_then(|s| s.trim_end_matches('%').parse::<f64>().ok())
            .is_some_and(|p| p >= 100.0)
    };
    let sec = |k: &str| plan[k].as_u64().map(|ms| ms / 1000 + 60);
    if full("current_weekly_used_percent") {
        sec("weekly_remains_time")
    } else if full("current_interval_used_percent") {
        sec("remains_time")
    } else {
        None
    }
}

fn db(x: f64) -> f64 {
    10f64.powf(x / 20.0)
}

/// Échantillons d'un WAV mono 16 bits à [`DUB_SAMPLE_RATE`]. La taille annoncée
/// peut dépasser le fichier (en-tête écrit avant la fin de la synthèse).
fn wav_data(b: &[u8]) -> Option<&[u8]> {
    if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"WAVE" {
        return None;
    }
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let mut i = 12;
    loop {
        let size = u32_at(i + 4)? as usize;
        let body = i + 8;
        match b.get(i..i + 4)? {
            b"fmt " => {
                let format = b.get(body..body + 4)?;
                let mono16 = format[2..] == [1, 0] && b.get(body + 14..body + 16)? == [16, 0];
                if !mono16 || u32_at(body + 4)? != DUB_SAMPLE_RATE {
                    return None;
                }
            }
            b"data" => return Some(&b[body..body.saturating_add(size).min(b.len())]),
            _ => {}
        }
        i = body.checked_add(size)?.checked_add(size % 2)?;
    }
}

/// Silences de bord retirés, niveau égalisé, bords adoucis. `None` : prise muette.
fn finish_take(pcm: &[u8]) -> Option<Vec<f64>> {
    let x: Vec<f64> = pcm
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0)
        .collect();
    let loud = |v: &f64| v.abs() > 0.01;
    let (first, last) = (x.iter().position(loud)?, x.iter().rposition(loud)?);
    let from = first.saturating_sub((0.02 * SR) as usize);
    let to = (last + (0.08 * SR) as usize).min(x.len());
    let mut x = x[from..to].to_vec();
    // Énergie de la parole : les pauses entre les mots ne comptent pas.
    let blocks: Vec<f64> = x
        .chunks((0.1 * SR) as usize)
        .map(|b| b.iter().map(|v| v * v).sum::<f64>() / b.len() as f64)
        .collect();
    let mean = blocks.iter().sum::<f64>() / blocks.len() as f64;
    let spoken: Vec<f64> = blocks.into_iter().filter(|e| *e > mean / 10.0).collect();
    let rms = (spoken.iter().sum::<f64>() / spoken.len().max(1) as f64).sqrt();
    let peak = x.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let gain = (db(SPEECH_DB) / rms).min(db(PEAK_MAX_DB) / peak);
    let fade = ((0.006 * SR) as usize).min(x.len() / 2).max(1);
    let n = x.len();
    for (i, v) in x.iter_mut().enumerate() {
        *v *= gain * (i.min(n - 1 - i) as f64 / fade as f64).min(1.0);
    }
    Some(x)
}

fn wav(samples: &[f64]) -> Vec<u8> {
    let size = samples.len() as u32 * 2;
    let mut b = Vec::with_capacity(44 + size as usize);
    b.extend(b"RIFF");
    b.extend((36 + size).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes()); // PCM
    b.extend(1u16.to_le_bytes()); // mono
    b.extend(DUB_SAMPLE_RATE.to_le_bytes());
    b.extend((DUB_SAMPLE_RATE * 2).to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(size.to_le_bytes());
    for v in samples {
        b.extend(((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    b
}

/// Client des voix MiniMax d'un doublage.
#[derive(Clone)]
pub struct MiniMaxVoice {
    key: String,
    url: String,
    takes: PathBuf,
    voices: Arc<Mutex<HashMap<String, &'static Casting>>>,
}

impl MiniMaxVoice {
    /// `takes` : dossier des prises déjà payées, pas encore publiées.
    pub fn new(key: String, url: String, takes: PathBuf) -> Self {
        MiniMaxVoice {
            key,
            url,
            takes,
            voices: Arc::default(),
        }
    }

    pub(crate) fn cast(&self, key: &str, speaker: u32) -> &'static Casting {
        let c = Casting::of(speaker);
        let mut voices = self.voices.lock().unwrap_or_else(|e| e.into_inner());
        voices.insert(key.into(), c);
        c
    }

    /// Dit `text` dans le WAV `out` ; rend la durée en secondes.
    pub(crate) async fn synth(
        &self,
        key: &str,
        text: &str,
        out: &Path,
        signal: Option<&AbortSignal>,
    ) -> Result<f64, VoiceError> {
        let voice = {
            let voices = self.voices.lock().unwrap_or_else(|e| e.into_inner());
            *voices.get(key).ok_or(VoiceError::UnknownVoice)?
        };
        let request = voice.request(text);
        let id = hex::encode(Sha256::digest(request.to_string()));
        let take = self.takes.join(format!("{id}.wav"));
        let disk = |e: std::io::Error| VoiceError::Failed(format!("prise MiniMax : {e}"));
        if !take.exists() {
            let audio = tokio::select! {
                r = self.speak(&request) => r?,
                _ = wait_aborted(signal) => return Err(VoiceError::Failed("synthèse interrompue".into())),
            };
            let pcm = wav_data(&audio)
                .ok_or_else(|| VoiceError::Failed("format audio MiniMax inattendu".into()))?;
            let samples = finish_take(pcm)
                .ok_or_else(|| VoiceError::Failed("prise MiniMax muette".into()))?;
            std::fs::create_dir_all(&self.takes).map_err(disk)?;
            // Deux répliques identiques peuvent être dites en même temps.
            let part = tempfile::NamedTempFile::new_in(&self.takes).map_err(disk)?;
            std::fs::write(part.path(), wav(&samples)).map_err(disk)?;
            part.persist(&take).map_err(|e| disk(e.error))?;
        }
        let size = std::fs::copy(&take, out).map_err(disk)?;
        Ok(size.saturating_sub(44) as f64 / 2.0 / SR)
    }

    async fn speak(&self, request: &Value) -> Result<Vec<u8>, VoiceError> {
        let mut waits = RETRY_SEC.iter();
        loop {
            let sent = crate::http::client()
                .post(format!("{}/v1/t2a_v2", self.url))
                .bearer_auth(&self.key)
                .timeout(REQUEST_TIMEOUT)
                .json(request)
                .send()
                .await;
            let refused = match sent {
                Ok(r) => {
                    let http = r.status().as_u16();
                    match r.bytes().await {
                        Ok(b) => {
                            let body = serde_json::from_slice(&b).unwrap_or(Value::Null);
                            match refusal(http, &body) {
                                None => {
                                    return body["data"]["audio"]
                                        .as_str()
                                        .and_then(|h| hex::decode(h).ok())
                                        .ok_or_else(|| {
                                            VoiceError::Failed("réponse MiniMax sans audio".into())
                                        })
                                }
                                Some(r) => r,
                            }
                        }
                        Err(_) => Refusal::Retry("réponse MiniMax interrompue".into()),
                    }
                }
                Err(e) if e.is_timeout() => Refusal::Retry("MiniMax ne répond pas".into()),
                Err(_) => Refusal::Retry("MiniMax injoignable".into()),
            };
            match refused {
                Refusal::Quota => {
                    let wait = self.quota_wait().await.unwrap_or(QUOTA_DEFAULT_SEC);
                    return Err(VoiceError::Quota(wait));
                }
                Refusal::Account(m) => return Err(VoiceError::Refused(m)),
                Refusal::Line(m) => return Err(VoiceError::Failed(m)),
                Refusal::Retry(m) => match waits.next() {
                    Some(&s) => tokio::time::sleep(Duration::from_secs(s)).await,
                    // Un quota épuisé peut aussi se présenter comme un débit dépassé.
                    None => {
                        return Err(match self.quota_wait().await {
                            Some(wait) => VoiceError::Quota(wait),
                            None => VoiceError::Outage(m),
                        })
                    }
                },
            }
        }
    }

    async fn quota_wait(&self) -> Option<u64> {
        let r = crate::http::client()
            .get(format!(
                "{}/backend/account/token_plan/remains_percent",
                self.url
            ))
            .bearer_auth(&self.key)
            .send()
            .await
            .ok()?;
        exhausted_for(&r.json().await.ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_point_final_du_commentateur_principal_devient_une_exclamation() {
        assert_eq!(Casting::of(0).line("Curry marque."), "Curry marque !");
        assert_eq!(Casting::of(0).line("Il attend..."), "Il attend...");
        assert_eq!(Casting::of(0).line("Quoi ?"), "Quoi ?");
        assert_eq!(Casting::of(1).line("Bien défendu."), "Bien défendu.");
    }

    #[test]
    fn erreurs_minimax_classees() {
        let e = |http, code: i64, msg: &str| {
            refusal(
                http,
                &json!({"base_resp": {"status_code": code, "status_msg": msg}}),
            )
        };
        assert_eq!(e(200, 0, "success"), None);
        assert_eq!(e(200, 2056, "x"), Some(Refusal::Quota));
        assert_eq!(e(429, 0, "Usage limit exceeded"), Some(Refusal::Quota));
        assert!(matches!(
            e(200, 1002, "rate limit"),
            Some(Refusal::Retry(_))
        ));
        assert!(matches!(
            e(200, 2062, "Token Plan rate limit reached"),
            Some(Refusal::Retry(_))
        ));
        assert!(matches!(
            refusal(502, &Value::Null),
            Some(Refusal::Retry(_))
        ));
        for code in [1004, 1008, 2049, 2061] {
            assert!(matches!(e(200, code, ""), Some(Refusal::Account(_))));
        }
        assert!(matches!(e(200, 1026, "sensitive"), Some(Refusal::Line(_))));
    }

    #[test]
    fn attente_du_quota_de_cinq_heures_puis_de_la_semaine() {
        let v = |five: &str, week: &str| {
            json!({"model_remains": [
                {"model_name": "video", "current_interval_used_percent": "100%", "remains_time": 1},
                {"model_name": "general", "current_interval_used_percent": five, "remains_time": 600_000,
                 "current_weekly_used_percent": week, "weekly_remains_time": 7_200_000},
            ]})
        };
        assert_eq!(exhausted_for(&v("25%", "2%")), None);
        assert_eq!(exhausted_for(&v("100%", "40%")), Some(660));
        assert_eq!(exhausted_for(&v("100%", "100%")), Some(7260));
        assert_eq!(exhausted_for(&Value::Null), None);
    }

    #[test]
    fn prise_rognee_et_mise_au_niveau() {
        assert!(finish_take(&[0; 9600]).is_none());
        let mut pcm = vec![0u8; 48_000]; // 1 s de silence
        for i in 0..24_000 {
            let v = (0.05 * (i as f64 * 0.05).sin() * 32767.0) as i16;
            pcm.extend(v.to_le_bytes());
        }
        pcm.extend(vec![0u8; 48_000]);
        let x = finish_take(&pcm).unwrap();
        assert!((x.len() as f64 / SR - 1.1).abs() < 0.02, "{}", x.len());
        let mid = &x[6_000..18_000];
        let rms = (mid.iter().map(|v| v * v).sum::<f64>() / mid.len() as f64).sqrt();
        assert!((20.0 * rms.log10() - SPEECH_DB).abs() < 0.5);
        let mut file = wav(&x);
        assert_eq!(wav_data(&file).unwrap().len(), 2 * x.len());
        // Taille inconnue à l'écriture de l'en-tête.
        file[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(wav_data(&file).unwrap().len(), 2 * x.len());
        assert!(wav_data(b"ID3").is_none() && wav_data(&file[..30]).is_none());
    }

    /// Vraies voix : `MINIMAX_API_KEY`, `MINIMAX_LINES` (JSON : [[voix, texte], …])
    /// et `MINIMAX_OUT` (dossier des WAV). Consomme le quota du forfait :
    /// `cargo test --lib vraies_voix_minimax -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "vraie API MiniMax"]
    async fn vraies_voix_minimax() {
        use crate::media::voice_ai::VoiceSession;
        let var = |k: &str| std::env::var(k).expect(k);
        let lines: Vec<(u32, String)> = serde_json::from_str(&var("MINIMAX_LINES")).unwrap();
        let out = PathBuf::from(var("MINIMAX_OUT"));
        let url = crate::settings::minimax_api_url();
        let s = VoiceSession::minimax(MiniMaxVoice::new(
            var("MINIMAX_API_KEY"),
            url,
            out.join("prises"),
        ));
        for k in 0..CAST.len() as u32 {
            s.cast(&k.to_string(), k);
        }
        let t0 = std::time::Instant::now();
        for (b, part) in lines.chunks(PARALLEL).enumerate() {
            let rows: Vec<Value> = part
                .iter()
                .enumerate()
                .map(|(i, (k, text))| {
                    let file = out.join(format!("{:02}.wav", b * PARALLEL + i));
                    json!({"key": k.to_string(), "text": text, "out": file.to_string_lossy()})
                })
                .collect();
            let (d, _) = s.synth_batch(&rows, None).await.unwrap();
            println!("{:5.1} s : {d:.2?}", t0.elapsed().as_secs_f64());
        }
    }
}
