//! Bilan du doublage d'un match (`kv_cache` `dub-stats:<id>`), affiché dans
//! les Paramètres à côté des bilans de traduction : durée de voix générée,
//! temps de calcul, vitesse (× temps réel), répliques accélérées ou décalées,
//! voix clonées ou de la bibliothèque. Cumulé sur les reprises d'un même
//! doublage, remis à zéro quand le doublage est refait.

use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub fn dub_stats_key(match_id: i64) -> String {
    format!("dub-stats:{match_id}")
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DubStats {
    /// Répliques (groupes de sous-titres) dites.
    pub lines: u64,
    /// Clé réellement utilisée pour la synthèse, y compris les répliques par lots.
    pub lines_by_voice: BTreeMap<u32, u64>,
    /// Durée de voix générée (s), avant calage.
    pub voice_sec: f64,
    /// Temps passé à synthétiser (s).
    pub compute_sec: f64,
    pub mix_sec: f64,
    pub batches: u64,
    pub batch_fallbacks: u64,
    /// Répliques pour lesquelles la seconde prise a été conservée.
    pub retakes: u64,
    /// Répliques accélérées (`atempo` > 1).
    pub accelerated: u64,
    /// Répliques démarrées en retard pour ne pas recouvrir la précédente.
    pub shifted: u64,
    /// Répliques en échec (ignorées).
    pub failed: u64,
    pub chunks: u64,
    pub voices_cloned: u64,
    pub voices_preset: u64,
    /// Temps total des travaux (s), chargement du moteur compris.
    pub seconds: f64,
}

impl DubStats {
    /// Vitesse : secondes de voix par seconde de calcul (× temps réel).
    pub fn speed(&self) -> Option<f64> {
        (self.compute_sec > 0.0).then(|| self.voice_sec / self.compute_sec)
    }

    pub fn add(&mut self, o: &DubStats) {
        self.lines += o.lines;
        for (&voice, &lines) in &o.lines_by_voice {
            *self.lines_by_voice.entry(voice).or_default() += lines;
        }
        self.voice_sec += o.voice_sec;
        self.compute_sec += o.compute_sec;
        self.mix_sec += o.mix_sec;
        self.batches += o.batches;
        self.batch_fallbacks += o.batch_fallbacks;
        self.retakes += o.retakes;
        self.accelerated += o.accelerated;
        self.shifted += o.shifted;
        self.failed += o.failed;
        self.chunks += o.chunks;
        self.voices_cloned += o.voices_cloned;
        self.voices_preset += o.voices_preset;
        self.seconds += o.seconds;
    }

    pub fn from_json(v: &Value) -> DubStats {
        let n = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        DubStats {
            lines: n("lines") as u64,
            lines_by_voice: serde_json::from_value(v["linesByVoice"].clone()).unwrap_or_default(),
            voice_sec: n("voiceSeconds"),
            compute_sec: n("computeSeconds"),
            mix_sec: n("mixSeconds"),
            batches: n("batches") as u64,
            batch_fallbacks: n("batchFallbacks") as u64,
            retakes: n("retakes") as u64,
            accelerated: n("accelerated") as u64,
            shifted: n("shifted") as u64,
            failed: n("failed") as u64,
            chunks: n("chunks") as u64,
            voices_cloned: n("voicesCloned") as u64,
            voices_preset: n("voicesPreset") as u64,
            seconds: n("seconds"),
        }
    }

    pub fn to_json(&self, label: &str, chunks_total: f64, finished: bool, device: &str) -> Value {
        let r1 = |x: f64| (x * 10.0).round() / 10.0;
        json!({
            "label": label,
            "lines": self.lines,
            "linesByVoice": self.lines_by_voice,
            "voiceSeconds": r1(self.voice_sec),
            "computeSeconds": r1(self.compute_sec),
            "mixSeconds": r1(self.mix_sec),
            "batches": self.batches,
            "batchFallbacks": self.batch_fallbacks,
            "retakes": self.retakes,
            // Secondes de voix par seconde de calcul : 2 = deux fois plus vite que le temps réel.
            "speed": self.speed().map(r1),
            "accelerated": self.accelerated,
            "shifted": self.shifted,
            "failed": self.failed,
            "chunks": self.chunks,
            "chunksTotal": chunks_total,
            "voicesCloned": self.voices_cloned,
            "voicesPreset": self.voices_preset,
            "seconds": self.seconds.round(),
            "finished": finished,
            "device": device,
        })
    }
}

/// Derniers bilans de doublage (un par match, le plus récent d'abord), pour
/// les Paramètres : `{ matchId, at, …bilan }`.
pub fn recent_dub_runs(c: &Connection, limit: i64) -> rusqlite::Result<Vec<Value>> {
    let mut st = c.prepare(
        "SELECT key, value, updated_at FROM kv_cache WHERE key LIKE 'dub-stats:%' \
         ORDER BY updated_at DESC LIMIT ?1",
    )?;
    let rows = st.query_map([limit], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (key, value, at) = row?;
        let Some(Value::Object(mut v)) = crate::jsval::js_parse(&value) else {
            continue;
        };
        let id = key.rsplit(':').next().and_then(|s| s.parse::<i64>().ok());
        v.insert("matchId".into(), json!(id));
        v.insert("at".into(), Value::from(at));
        out.push(Value::Object(v));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilan_cumule_et_vitesse() {
        let mut a = DubStats {
            lines: 10,
            lines_by_voice: BTreeMap::from([(0, 7), (1, 3)]),
            voice_sec: 60.0,
            compute_sec: 30.0,
            accelerated: 3,
            retakes: 2,
            shifted: 1,
            ..Default::default()
        };
        a.add(&DubStats {
            lines: 5,
            lines_by_voice: BTreeMap::from([(1, 5)]),
            voice_sec: 30.0,
            compute_sec: 30.0,
            voices_cloned: 2,
            retakes: 1,
            ..Default::default()
        });
        assert_eq!(a.lines, 15);
        assert_eq!(a.speed(), Some(1.5));
        let v = a.to_json("A @ B", 10.0, false, "cuda");
        assert_eq!(DubStats::from_json(&v).lines, 15);
        assert_eq!(
            DubStats::from_json(&v).lines_by_voice,
            BTreeMap::from([(0, 7), (1, 8)])
        );
        assert!(DubStats::from_json(&json!({"lines": 2}))
            .lines_by_voice
            .is_empty());
        assert_eq!(DubStats::from_json(&v).retakes, 3);
        assert_eq!(DubStats::from_json(&json!({"lines": 2})).retakes, 0);
        assert_eq!(v["voicesCloned"], 2);
        assert_eq!(DubStats::default().speed(), None);
    }
}
