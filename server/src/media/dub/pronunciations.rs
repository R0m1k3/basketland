//! Prononciations propres à une piste. Elles s'appliquent uniquement au
//! texte lu et jamais à une référence, à la transcription ou au traducteur.

use crate::js::jsre;
use regex::Regex;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Pronunciations {
    pattern: Option<Regex>,
    readings: BTreeMap<String, String>,
}

impl Pronunciations {
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw.chars().count() > 2000 {
            return Err("La liste des prononciations dépasse 2 000 caractères.".into());
        }
        let mut readings = BTreeMap::new();
        for (i, line) in raw.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let invalid = || {
                format!(
                "Ligne {} invalide. Écrivez un nom et sa prononciation, par exemple Wemby = Ouèm-bi.",
                i + 1
            )
            };
            let (name, sound) = line.split_once('=').ok_or_else(invalid)?;
            let (name, sound) = (name.trim(), sound.trim());
            if !jsre!(r"^\p{L}[\p{L}\p{M}0-9 .’'‑-]{0,62}[\p{L}\p{M}0-9]$").is_match(name)
                || !jsre!(r"^\p{L}[\p{L}\p{M} ’'‑-]{0,63}$").is_match(sound)
                || sound.chars().count() > 3 * name.chars().count() + 8
            {
                return Err(invalid());
            }
            if readings
                .insert(name.to_lowercase(), sound.to_owned())
                .is_some()
            {
                return Err(format!(
                    "Le nom de la ligne {} figure déjà dans la liste.",
                    i + 1
                ));
            }
        }
        if readings.is_empty() {
            return Ok(Self::default());
        }
        // Un nom complet l'emporte sur le seul prénom. Les choix sont
        // littéraux et ne sont jamais réappliqués au texte de remplacement.
        let mut names: Vec<_> = readings.keys().collect();
        names.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let choices = names
            .into_iter()
            .map(|n| regex::escape(n))
            .collect::<Vec<_>>()
            .join("|");
        let pattern = Regex::new(&format!(r"(?i)\b(?:{choices})\b"))
            .map_err(|_| "Impossible de lire la liste des prononciations.".to_owned())?;
        Ok(Self {
            pattern: Some(pattern),
            readings,
        })
    }

    pub fn apply(&self, text: String) -> String {
        let Some(pattern) = &self.pattern else {
            return text;
        };
        pattern
            .replace_all(&text, |c: &regex::Captures| {
                self.readings
                    .get(&c[0].to_lowercase())
                    .cloned()
                    .unwrap_or_else(|| c[0].to_owned())
            })
            .into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_entiers_et_un_seul_passage() {
        let p = Pronunciations::parse("Jaylen = Jay\nJaylen Brown = Djé-lène Braoun\nJay = Djeï\nCP3 = Cé Pé Trois\nD.J = Di Djé").unwrap();
        assert_eq!(
            p.apply("JAYLEN Brown et Jaylen. Jaylenne, CP3, D.J et DAJ, 3/4.".into()),
            "Djé-lène Braoun et Jay. Jaylenne, Cé Pé Trois, Di Djé et DAJ, 3/4."
        );
        assert_eq!(
            Pronunciations::parse("\n").unwrap().apply("Test".into()),
            "Test"
        );
    }

    #[test]
    fn refuse_les_doublons_les_motifs_et_les_scores() {
        for bad in [
            "nom",
            "=Test",
            "Nom=",
            "1=Un",
            "12-2 = OK",
            "Nom = 12",
            ".*=Tous",
            "Nom = Test = encore",
            "Nom = Test\nNOM = Autre",
            "Fox = un texte beaucoup trop long pour un nom",
        ] {
            assert!(Pronunciations::parse(bad).is_err(), "{bad}");
        }
    }
}
