//! Montage d'un tronçon doublé : `duration`
//! secondes de silence, chaque réplique posée à sa place (accélérée si
//! besoin), en AAC mono 24 kHz dans un MP4 audio (.m4a).

use super::text::DUB_SAMPLE_RATE;
use crate::js::{self, jsre};
use crate::media::abort::{wait_aborted, AbortSignal};
use crate::media::audio::ffmpeg_bin;
use crate::media::proc::{exit_code_text, keep_tail, lower_priority, spawn_error_text};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// Réplique à monter (`AssembleClip`).
#[derive(Debug, Clone, PartialEq)]
pub struct AssembleClip {
    /// WAV de la réplique.
    pub file: String,
    /// Position dans le tronçon (s, 0 = début du tronçon).
    pub at: f64,
    /// Accélération (`atempo`), 1 = aucune.
    pub tempo: f64,
}

/// Chaque branche commence à la première réplique de sa plage. On ne
/// décale que la branche droite à chaque étage, puis le bloc final.
/// Les décalages sont des différences de positions arrondies en échantillons.
fn mix_tree(chains: &mut Vec<String>, offsets: &[u64], first: usize, last: usize) -> String {
    if last - first == 1 {
        return format!("[c{first}]");
    }
    let mid = first + (last - first) / 2;
    let left = mix_tree(chains, offsets, first, mid);
    let right = mix_tree(chains, offsets, mid, last);
    let delay = offsets[mid] - offsets[first];
    chains.push(format!("{right}adelay=delays={delay}S:all=1[d{mid}]"));
    chains.push(format!(
        "{left}[d{mid}]amix=inputs=2:duration=longest:dropout_transition=0:normalize=0[m{mid}]"
    ));
    format!("[m{mid}]")
}

/// Arguments de ffmpeg pour un montage.
pub fn assemble_args(clips: &[AssembleClip], duration: f64, out_file: &str) -> Vec<String> {
    mix_args(clips, duration, out_file, clips.len() >= 4)
}

fn dub_bitrate(value: Option<&str>) -> &'static str {
    match value.map(str::trim) {
        Some("48") => "48k",
        Some("64") => "64k",
        Some("80") => "80k",
        _ => "96k",
    }
}

fn mix_args(clips: &[AssembleClip], duration: f64, out_file: &str, tree: bool) -> Vec<String> {
    let sr = DUB_SAMPLE_RATE;
    let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-t"]
        .map(String::from)
        .to_vec();
    args.push(format!("{:.3}", duration.max(0.1)));
    args.push("-i".into());
    args.push(format!("anullsrc=r={sr}:cl=mono"));
    for c in clips {
        args.push("-i".into());
        args.push(c.file.clone());
    }
    if clips.is_empty() {
        args.extend(["-map".into(), "0:a".into()]);
    } else {
        let offsets: Vec<u64> = clips
            .iter()
            .map(|c| (c.at * sr as f64).round() as u64)
            .collect();
        let grouped = tree && offsets.is_sorted();
        let mut chains: Vec<String> = clips
            .iter()
            .enumerate()
            .map(|(k, c)| {
                let tempo = if c.tempo > 1.0 {
                    format!(",atempo={:.3}", c.tempo)
                } else {
                    String::new()
                };
                let shift = if grouped {
                    String::new()
                } else {
                    format!(",adelay=delays={}S:all=1", offsets[k])
                };
                format!(
                    "[{}:a]aresample={sr},aformat=sample_fmts=fltp:channel_layouts=mono{tempo}{shift}[c{k}]",
                    k + 1
                )
            })
            .collect();
        let (inputs, n) = if grouped {
            let root = mix_tree(&mut chains, &offsets, 0, clips.len());
            let delay = offsets[0];
            chains.push(format!("{root}adelay=delays={delay}S:all=1[voices]"));
            ("[voices]".to_string(), 2)
        } else {
            let labels = (0..clips.len()).map(|k| format!("[c{k}]")).collect();
            (labels, clips.len() + 1)
        };
        let mix = format!(
            "[0:a]{inputs}amix=inputs={n}:duration=first:dropout_transition=0:normalize=0[out]"
        );
        args.push("-filter_complex".into());
        args.push(format!("{};{mix}", chains.join(";")));
        args.extend(["-map".into(), "[out]".into()]);
    }
    for a in [
        "-ac",
        "1",
        "-ar",
        &sr.to_string(),
        "-c:a",
        "aac",
        "-b:a",
        dub_bitrate(std::env::var("DUB_AAC_KBPS").ok().as_deref()),
        "-movflags",
        "+faststart",
        "-f",
        "mp4",
        "-y",
        out_file,
    ] {
        args.push(a.to_string());
    }
    args
}

/// `assembleChunk` : écrit `out_file` tel quel (l'appelant écrit dans un
/// .part puis renomme). Délai : 5 min ; arrêté net par le signal.
pub async fn assemble_chunk(
    clips: &[AssembleClip],
    duration: f64,
    out_file: &str,
    signal: Option<&AbortSignal>,
) -> Result<(), String> {
    let bin = ffmpeg_bin();
    let mut child = Command::new(&bin)
        .args(assemble_args(clips, duration, out_file))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| spawn_error_text(&bin, &e))?;
    lower_priority(child.id());
    let mut err_pipe = child.stderr.take().expect("stderr");
    let mut err = String::new();
    let deadline = tokio::time::sleep(Duration::from_secs(5 * 60));
    tokio::pin!(deadline);
    let mut buf = vec![0u8; 4096];
    let mut stderr_open = true;
    let mut killed = false;
    let status = loop {
        tokio::select! {
            r = err_pipe.read(&mut buf), if stderr_open => match r {
                Ok(n) if n > 0 => keep_tail(&mut err, &String::from_utf8_lossy(&buf[..n]), 600),
                _ => stderr_open = false,
            },
            st = child.wait() => break st.ok(),
            _ = &mut deadline, if !killed => { killed = true; let _ = child.start_kill(); }
            _ = wait_aborted(signal), if !killed => { killed = true; let _ = child.start_kill(); }
        }
    };
    if let Ok(Ok(n)) =
        tokio::time::timeout(Duration::from_millis(200), err_pipe.read(&mut buf)).await
    {
        keep_tail(&mut err, &String::from_utf8_lossy(&buf[..n]), 600);
    }
    let size = std::fs::metadata(out_file).map(|m| m.len()).unwrap_or(0);
    if status.as_ref().and_then(|s| s.code()) == Some(0) && size > 0 {
        Ok(())
    } else {
        Err(format!(
            "ffmpeg montage code {}: {}",
            exit_code_text(status.as_ref()),
            js::trim(&jsre!(r"\s+").replace_all(&err, " "))
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn debit_aac_et_arrondi_du_tempo() {
        assert_eq!(dub_bitrate(None), "96k");
        assert_eq!(dub_bitrate(Some("-3")), "96k");
        assert_eq!(dub_bitrate(Some(" 48 ")), "48k");
        assert_eq!(dub_bitrate(Some("80")), "80k");
        let clip = AssembleClip {
            file: "a.wav".into(),
            at: 0.0,
            tempo: 1.001,
        };
        let args = assemble_args(&[clip], 1.0, "a.m4a");
        assert!(args.iter().any(|arg| arg.contains("atempo=1.001")));
    }

    #[test]
    fn montage_groupe_identique_au_montage_direct() {
        let bin = ffmpeg_bin();
        if Command::new(&bin).arg("-version").output().is_err() {
            eprintln!("FFmpeg indisponible");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("tone.wav");
        let tone = Command::new(&bin)
            .args(["-f", "lavfi", "-i", "sine=frequency=550:duration=0.25"])
            .arg(&wav)
            .output()
            .unwrap();
        assert!(tone.status.success());
        let clips: Vec<_> = (0..95)
            .map(|k| AssembleClip {
                file: wav.to_string_lossy().into_owned(),
                at: 0.153 + 3.12 * f64::from(k),
                tempo: if k % 3 == 0 { 1.22 } else { 1.0 },
            })
            .collect();
        let render = |tree| {
            let mut args = mix_args(&clips, 300.0, "test.m4a", tree);
            let stop = args.iter().position(|a| a == "-c:a").unwrap();
            args.truncate(stop);
            let start = std::time::Instant::now();
            let out = Command::new(&bin)
                .args(args)
                .args(["-f", "s16le", "pipe:1"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{:?}", out.stderr);
            use std::io::Write;
            let ms = start.elapsed().as_millis();
            let label = format!("Mix 95 voix / 300 s, arbre={tree} : {ms} ms");
            let _ = writeln!(std::io::stderr(), "{label}");
            out.stdout
        };
        let direct = render(false);
        let grouped = render(true);
        assert!(direct.iter().any(|b| *b != 0));
        assert_eq!(direct.len(), grouped.len());
        assert!(direct == grouped, "échantillons décalés ou modifiés");
    }
}
