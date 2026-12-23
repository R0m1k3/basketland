//! Relecture à la demande. Seul un administrateur a accès aux originaux,
//! y compris les répliques que la traduction automatique a dû écarter.

use super::{
    blocking, db_error, error, guarded, json_write, match_of, ok, require_admin, AppState, Body,
    HeaderMap, OriginalUri, Path, Response, State, StatusCode,
};
use crate::commentary_db::{self as cdb, CommentaryCueRow, CommentaryTrackRow};
use crate::db;
use crate::media::dub::{self, cues_signature};
use crate::settings::{keys, Settings};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn track(c: &Connection, id: i64) -> rusqlite::Result<Option<CommentaryTrackRow>> {
    let replay = db::get_match(c, id)?.and_then(|m| m.video_ok_id);
    Ok(cdb::get_commentary_track(c, id)?.filter(|t| {
        t.complete == 1 && t.cues > 0 && !t.ok_id.is_empty() && Some(&t.ok_id) == replay.as_ref()
    }))
}

// Une correction sur une autre phrase n'invalide pas celle-ci. Une nouvelle
// vidéo ou une nouvelle traduction, si, même si les numéros sont réutilisés.
fn revision(t: &CommentaryTrackRow, cue: &CommentaryCueRow) -> String {
    let value = json!([
        t.match_id,
        cdb::commentary_key(t),
        t.created_at,
        cues_signature(std::slice::from_ref(cue))
    ]);
    hex::encode(Sha256::digest(value.to_string()))
}

fn line(t: &CommentaryTrackRow, cue: &CommentaryCueRow) -> Value {
    json!({
        "seq": cue.seq,
        "start": cue.start_ts,
        "end": cue.end_ts,
        "en": cue.text_en,
        "fr": (cue.untranslated == 0).then_some(&cue.text_fr),
        "revision": revision(t, cue),
    })
}

pub async fn list(
    State(st): State<AppState>,
    Path(raw): Path<String>,
    uri: OriginalUri,
    headers: HeaderMap,
) -> Response {
    let fut = async {
        if let Err(r) = require_admin(&st, &headers).await {
            return r;
        }
        let id = match match_of(&st, &raw).await {
            Ok(m) => m.id,
            Err(r) => return r,
        };
        let result = st
            .db
            .run(move |c| {
                db::tx(c, || {
                    let Some(t) = track(c, id)? else {
                        return Ok(None);
                    };
                    let lines = cdb::get_commentary_cues(c, id)?
                        .iter()
                        .map(|cue| line(&t, cue))
                        .collect::<Vec<_>>();
                    Ok(Some(lines))
                })
            })
            .await;
        match result {
            Ok(Some(lines)) => ok(json!({ "lines": lines })),
            Ok(None) => error(
                StatusCode::CONFLICT,
                "La traduction du replay actuel doit être terminée.",
            ),
            Err(e) => db_error(e),
        }
    };
    guarded(&st, &uri, &headers, fut).await
}

#[derive(serde::Deserialize)]
struct Edit {
    seq: i64,
    revision: String,
    fr: String,
}

impl Edit {
    fn parse(body: Value) -> Result<Self, &'static str> {
        let mut edit = serde_json::from_value::<Self>(body)
            .map_err(|_| "Phrase, version ou texte manquant.")?;
        edit.fr = edit.fr.trim().to_owned();
        if edit.fr.is_empty()
            || edit.fr.chars().count() > 320
            || edit
                .fr
                .chars()
                .any(|ch| ch.is_control() || matches!(ch, '<' | '>' | '\u{2028}' | '\u{2029}'))
        {
            return Err("Écrivez de 1 à 320 caractères sur une ligne, sans balise.");
        }
        Ok(edit)
    }

    fn current(
        &self,
        c: &Connection,
        id: i64,
    ) -> rusqlite::Result<Option<(CommentaryTrackRow, CommentaryCueRow)>> {
        let Some(t) = track(c, id)? else {
            return Ok(None);
        };
        let Some(cue) = cdb::get_commentary_cue(c, id, self.seq)? else {
            return Ok(None);
        };
        Ok((revision(&t, &cue) == self.revision).then_some((t, cue)))
    }
}

fn stale() -> Response {
    crate::api::json_response(
        StatusCode::CONFLICT,
        &json!({
            "error": "Le replay ou la phrase a changé. Rechargez la liste avant de corriger.",
            "stale": true,
        }),
    )
}

fn save(c: &Connection, id: i64, edit: Edit) -> rusqlite::Result<Option<Value>> {
    db::tx_immediate(c, || {
        let Some((t, mut cue)) = edit.current(c, id)? else {
            return Ok(None);
        };
        let changed = cue.untranslated != 0 || cue.text_fr != edit.fr;
        if changed {
            cdb::set_commentary_cue_translation(c, id, cue.seq, &edit.fr)?;
            cue.text_fr = edit.fr;
            cue.untranslated = 0;
        }
        Ok(Some(json!({ "line": line(&t, &cue), "changed": changed })))
    })
}

async fn review_input(
    st: &AppState,
    raw: &str,
    headers: &HeaderMap,
    body: Body,
) -> Result<(i64, Edit, Option<&'static str>), Response> {
    require_admin(st, headers).await?;
    let id = match_of(st, raw).await?.id;
    let body = json_write(headers, body).await?;
    let voice = match body.get("gender").and_then(Value::as_str) {
        Some("female") => Some("female"),
        Some("male") => Some("male"),
        _ => None,
    };
    let edit = Edit::parse(body).map_err(|message| error(StatusCode::BAD_REQUEST, message))?;
    Ok((id, edit, voice))
}

pub async fn correct(
    State(st): State<AppState>,
    Path(raw): Path<String>,
    uri: OriginalUri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let fut = async {
        let (id, edit, _) = match review_input(&st, &raw, &headers, body).await {
            Ok(input) => input,
            Err(r) => return r,
        };
        let result = blocking(&st, move |m| {
            if m.commentary.running_match_id() == Some(id)
                || m.commentary.queue_position(id).is_some()
                || m.dub.running_match_id() == Some(id)
                || m.dub.queue_position(id).is_some()
            {
                return error(
                    StatusCode::CONFLICT,
                    "Attendez la fin de la traduction ou du doublage de ce match.",
                );
            }
            match m.commentary.db().with(|c| save(c, id, edit)) {
                Ok(Some(data)) => ok(data),
                Ok(None) => stale(),
                Err(e) => db_error(e),
            }
        })
        .await;
        result.unwrap_or_else(|r| r)
    };
    guarded(&st, &uri, &headers, fut).await
}

struct Draft {
    cue: CommentaryCueRow,
    next: Option<f64>,
    pronunciations: String,
    from_track: bool,
}

impl Draft {
    /// La reprise d'une VF conserve son dictionnaire, même si les réglages
    /// généraux ont changé. Ne lire que les prononciations, jamais le timbre.
    fn load(c: &Connection, id: i64, edit: Edit) -> rusqlite::Result<Option<Self>> {
        db::tx(c, || {
            let Some((track, mut cue)) = edit.current(c, id)? else {
                return Ok(None);
            };
            cue.text_fr = edit.fr;
            cue.untranslated = 0;
            let next = c.query_row(
                "SELECT MIN(start_ts) FROM commentary_cues WHERE match_id = ?1 AND start_ts > ?2",
                rusqlite::params![id, cue.start_ts],
                |row| row.get::<_, Option<f64>>(0),
            )?;
            let saved = crate::dub_db::get_dub_track(c, id)?
                .filter(|t| {
                    t.ok_id == track.ok_id && t.commentary_key == cdb::commentary_key(&track)
                })
                .map(|t| dub::DubSpeakers::parse(&t.speakers))
                .filter(|state| !state.voices.is_empty());
            let from_track = saved.is_some();
            let pronunciations = match saved {
                Some(state) => state.pronunciations,
                None => Settings::load(c)?
                    .get(keys::DUB_PRONUNCIATIONS)
                    .unwrap_or_default()
                    .to_owned(),
            };
            Ok(Some(Self {
                cue,
                next,
                pronunciations,
                from_track,
            }))
        })
    }

    fn fit(&self, duration: f64) -> dub::CueFit {
        dub::fit_cue(duration, self.cue.start_ts, self.cue.end_ts, self.next)
    }

    /// Réplique isolée. La VF complète peut la réunir avec ses voisines
    /// ou décaler son début si la réplique précédente finit plus tard.
    fn spoken(&self) -> Option<String> {
        let group = dub::group_cues(std::slice::from_ref(&self.cue), &[self.cue.speaker]).pop()?;
        let readings = dub::Pronunciations::parse(&self.pronunciations).unwrap_or_default();
        let text = readings.apply(dub::spoken(&group, self.fit(0.0).slot));
        text.chars().any(char::is_alphanumeric).then_some(text)
    }
}

/// POST /api/matches/{id}/subtitles/review/preview. L’essai utilise les
/// deux voix de démonstration et n’écrit ni sous-titre ni fichier de piste.
pub async fn preview(
    State(st): State<AppState>,
    Path(raw): Path<String>,
    uri: OriginalUri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let fut = async {
        let (id, edit, voice) = match review_input(&st, &raw, &headers, body).await {
            Ok(input) => input,
            Err(r) => return r,
        };
        let Some(gender) = voice else {
            return error(
                StatusCode::BAD_REQUEST,
                "Choisissez une voix française pour l’essai.",
            );
        };
        let draft = match st.db.run(move |c| Draft::load(c, id, edit)).await {
            Ok(Some(draft)) => draft,
            Ok(None) => return stale(),
            Err(e) => return db_error(e),
        };
        let Some(text) = draft.spoken() else {
            return error(StatusCode::BAD_REQUEST, "Ajoutez du texte à prononcer.");
        };
        let sample = crate::routes_settings::preview_audio(
            &st,
            &text,
            gender,
            draft.fit(0.0).slot,
            draft.cue.emphasis,
        )
        .await;
        let (mut wav, duration) = match sample {
            Ok(ok) => ok,
            Err(r) => return r,
        };
        let fit = draft.fit(duration);
        let timing = json!({
            "duration": duration,
            "slot": fit.slot,
            "tempo": fit.tempo,
            "overrun": fit.overrun,
            "track": draft.from_track,
        });
        if let Ok(value) = timing.to_string().parse() {
            wav.headers_mut().insert("x-basketland-preview", value);
        }
        wav
    };
    guarded(&st, &uri, &headers, fut).await
}
