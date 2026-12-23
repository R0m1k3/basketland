#!/usr/bin/env python3
"""
Voix du doublage français, embarquées dans le conteneur BasketLand :
Reverb-TTS (Software Mansion, 297M paramètres, poids CC-BY-NC, usage
personnel) clone la voix des vrais commentateurs anglais à partir d'un court
extrait du replay, puis leur fait dire le texte français.

Processus de travail piloté par le serveur via stdin/stdout, une requête JSON
par ligne, une réponse par ligne (même famille que scripts/whisper_worker.py) :
  ← {"event": "ready", "device": "cuda", "model": "software-mansion/Reverb-TTS", "sample_rate": 24000}
  → {"id": 1, "op": "voice", "key": "m123-s0", "file": "/abs/chunk.ogg", "start": 12.3, "end": 19.8,
     "text": "exact English transcript", "language": "en"}
  ← {"id": 1, "ok": true, "duration": 7.5}
  → {"id": 2, "op": "preset", "key": "m123-s3", "gender": "male" | "female"}
  ← {"id": 2, "ok": true, "name": "fr_male_standard"}
  → {"id": 3, "op": "synth", "key": "m123-s0", "text": "Texte français", "language": "fr",
     "slot": 2.5, "emphasis": 1, "out": "/abs/line-0003.wav"}
  ← {"id": 3, "ok": true, "duration": 2.31, "sample_rate": 24000}
  → {"id": 4, "op": "drop", "key": "m123-s0"}
  ← {"id": 4, "ok": true}
  ← {"id": n, "ok": false, "error": "…"}   (le processus continue)

- `voice` : l'extrait est coupé EXACTEMENT à [start, end] du fichier (ffmpeg :
  ogg, m4a, wav… quel que soit le format), sans inclure les mots voisins. Un fondu de 20 ms
  aux deux bords et 120 ms de silence final isolent la voix de référence. La foule et la musique sont retirées avant le
  clonage (DeepFilterNet, binaire `deep-filter`, processeur, ≈ 1 s) : sinon le
  clone reproduit le bruit de fond dans chaque réplique. Sans le binaire,
  l'extrait brut sert (signalé dans le journal). Avant toute mise en cache,
  Whisper Tiny sur CPU vérifie le texte sur l’extrait nettoyé. Si la fin
  diverge ou si cette vérification est impossible, le serveur essaie
  un autre extrait ou une voix française. La voix (codes du codec + transcription) reste
  en mémoire et, avec `--cache-dir`, dans `<cache-dir>/<key>.pt` avec une
  empreinte (fichier : chemin, taille, date ; start, end, texte) : un `voice`
  identique après redémarrage recharge le fichier sans recalcul.
- `preset` : voix française fournie avec le modèle (fr_male_standard /
  fr_female_standard), pour le « Duo français » et les essais de prononciation.
- `synth` : clé inconnue → ok:false, error "unknown voice" (le serveur renvoie
  alors `voice` ou `preset`). Le wav (mono, 16 bits) est écrit en `<out>.part`
  puis renommé. Toutes les voix visent −19,5 LUFS en mono, avec une
  marge de 4 dB sur les crêtes avant montage. L’emphase de la VO ne
  modifie pas le volume. Le paramètre « slot » donne
  le temps disponible en secondes pour la réplique.
  Une prise muette, trop courte ou anormalement longue est refaite une fois.
  Si la seconde prise est également inutilisable, le worker signale l'échec.
- `drop` : oublie la voix (mémoire ET fichier du cache disque).
- `--download-only` : télécharge les modèles (Reverb-TTS, codec, voix
  prédéfinies, contrôle des voix) puis {"event": "downloaded"} et quitte ; progression
  {"event": "progress", "done": octets, "total": octets} toutes les 5 s.
  Sans lui, le modèle est téléchargé au premier usage (jamais au build).

stdout ne porte QUE le protocole ; les journaux vont sur stderr.
Variables : VOICE_VARIANT (fp32|fp16|int8|int4, défaut int8 : poids téléchargés
dans cette précision, convertis au chargement), WHISPER_PYTHON (environnement
faster-whisper, par défaut /opt/whisper/bin/python, pour la référence seulement).
"""
import argparse
import fnmatch
from functools import lru_cache
import json
import os
import re
import subprocess
import sys
import threading
import time
import traceback

# Canal du protocole : copie de stdout prise avant de renvoyer stdout sur
# stderr (les bibliothèques écrivent parfois sur stdout).
_PROTO = os.fdopen(os.dup(1), "w", encoding="utf-8")
os.dup2(2, 1)
sys.stdout = sys.stderr

TAG = "[voix]"
MODEL = "software-mansion/Reverb-TTS"
CHECK_MODEL = "Systran/faster-whisper-tiny"
CHECK_REVISION = "d90ca5fe260221311c53c58e660288d3deb8d356"
CHECK_FILES = ["config.json", "model.bin", "tokenizer.json", "vocabulary.txt"]
LOCK = threading.Lock()
KEY_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
FADE_SEC = 0.02
REF_TAIL_MS = 120
OUTPUT_FADE_SEC = 0.006
VOICE_LUFS = -19.5  # cible par réplique mono à 24 kHz
PEAK_MAX = 10 ** (-4 / 20)  # marge pour l’encodage AAC et l’ambiance
REF_MIN, REF_WARN, REF_MAX = 1.0, 12.0, 20.0


def log(msg: str) -> None:
    print(f"{TAG} {msg}", file=sys.stderr, flush=True)


def send(obj: dict) -> None:
    with LOCK:
        _PROTO.write(json.dumps(obj, ensure_ascii=False) + "\n")
        _PROTO.flush()


# ------------------------------------------------------------------ téléchargement


def variant() -> str:
    v = (os.environ.get("VOICE_VARIANT") or "int8").strip().lower()
    return v if v in ("fp32", "fp16", "int8", "int4") else "int8"


def sources():
    """(dépôt, révision, motifs de fichiers) de tout ce que le worker lit."""
    from reverb_tts import tts as T

    return [
        (T.REPOSITORY, T.REVISION, [f"model/safetensors/{variant()}/*", "model/tokenizer*", "model/chat_template.jinja", "voices/*"]),
        (T.CODEC, T.CODEC_REVISION, None),
    ]


def dir_size(path: str) -> int:
    total = 0
    for root, _dirs, files in os.walk(path):
        for f in files:
            p = os.path.join(root, f)
            if not os.path.islink(p):
                try:
                    total += os.lstat(p).st_size
                except OSError:
                    pass
    return total


def fetch(on_progress=None, *, include_check=False) -> str:
    """
    Télécharge (si besoin) les fichiers du modèle et du codec dans le cache
    (`--download-root`, via HF_HUB_CACHE) et rend le dossier local du modèle.
    Une marque `.basketland-complet` n'est posée qu'après un téléchargement
    allé au bout : sans elle (téléchargement interrompu) on reprend.
    """
    from huggingface_hub import HfApi, constants, snapshot_download

    paths, todo = [], []
    downloads = sources()
    if include_check:
        downloads.append((CHECK_MODEL, CHECK_REVISION, CHECK_FILES))
    for repo, rev, patterns in downloads:
        try:
            p = snapshot_download(repo, revision=rev, allow_patterns=patterns, local_files_only=True)
            if os.path.exists(os.path.join(p, ".basketland-complet-" + variant())):
                paths.append(p)
                continue
        except Exception:
            pass
        paths.append(None)
        todo.append((repo, rev, patterns))
    if not todo:
        return paths[0]
    total = 0
    for repo, rev, patterns in todo:
        try:
            info = HfApi().model_info(repo, revision=rev, files_metadata=True)
            total += sum((s.size or 0) for s in info.siblings or [] if not patterns or any(fnmatch.fnmatch(s.rfilename, g) for g in patterns))
        except Exception:
            pass
    log(f"téléchargement du modèle de voix (premier usage{f', {total / 1e9:.1f} Go'.replace('.', ',') if total else ''})…")
    stop = threading.Event()
    folders = [os.path.join(constants.HF_HUB_CACHE, "models--" + r.replace("/", "--")) for r, _, _ in todo]

    def watch() -> None:
        last = 0
        while not stop.wait(5):
            done = sum(dir_size(f) for f in folders)
            if on_progress:
                on_progress(done, total)
            if total:
                tenth = min(9, int(done * 10 / total))
                if tenth > last:
                    last = tenth
                    log(f"téléchargement : {tenth * 10} % ({done / 1e6:.0f} / {total / 1e6:.0f} Mo)")

    threading.Thread(target=watch, daemon=True).start()
    try:
        out = []
        for repo, rev, patterns in todo:
            p = snapshot_download(repo, revision=rev, allow_patterns=patterns)
            with open(os.path.join(p, ".basketland-complet-" + variant()), "w", encoding="utf-8") as f:
                f.write("ok\n")
            out.append(p)
    finally:
        stop.set()
    log("modèle de voix téléchargé")
    if on_progress and total:
        on_progress(total, total)
    return paths[0] or out[0]


# ------------------------------------------------------------------ contrôle du transfert


def check_codes(codes) -> None:
    """Un extrait audible peut tout de même donner une empreinte nulle.
    Reverb récite alors la référence anglaise en tête de chaque réplique."""
    import numpy as np

    # Codec Higgs Audio V2 de cette révision de Reverb : 8 niveaux,
    # 1 024 valeurs possibles, 25 trames par seconde. La plus courte
    # référence admise dure une seconde, hors silence ajouté à la fin.
    codes = np.asarray(codes)
    if (codes.ndim != 2 or codes.shape[0] != 8 or not 20 <= codes.shape[1] <= 510
            or not np.issubdtype(codes.dtype, np.integer)
            or codes.min() < 0 or codes.max() >= 1024
            or np.any(np.all(codes == codes[:, :1], axis=1))):
        raise ValueError("codes de voix absents, invalides ou constants")


def reference_matches(reference: str, heard: str) -> bool:
    """Comparer aussi la fin de l’extrait. Quelques mots manquants peuvent
    passer inaperçus au milieu de plusieurs secondes de parole correcte."""
    import unicodedata

    def letters(s):
        return "".join(c for c in unicodedata.normalize("NFD", s.casefold()) if c.isalnum())

    if not reference or not heard or len(heard) > 2048 or len(reference) > 2048:
        return False
    target, actual = letters(reference), letters(heard)
    if not target or not actual or abs(len(actual) - len(target)) > len(target) * 0.3:
        return False

    def distance(a, b):
        row = list(range(len(b) + 1))
        for i, ca in enumerate(a, 1):
            prev, row = row, [i]
            for j, cb in enumerate(b, 1):
                row.append(min(row[-1] + 1, prev[j] + 1, prev[j - 1] + (ca != cb)))
        return row[-1]
    return (distance(target[-10:], actual[-10:]) <= 4
            and distance(target, actual) <= len(target) * 0.3)


def hear_reference(language: str) -> None:
    """Isoler Whisper dans l’environnement de transcription. L’extrait circule
    uniquement dans le tube local, jamais dans les arguments ou un journal."""
    import io
    from faster_whisper import WhisperModel
    from huggingface_hub import snapshot_download

    try:
        folder = snapshot_download(CHECK_MODEL, revision=CHECK_REVISION, local_files_only=True)
    except OSError:
        folder = ""
    if not folder or not all(os.path.isfile(os.path.join(folder, f)) for f in CHECK_FILES):
        folder = snapshot_download(CHECK_MODEL, revision=CHECK_REVISION, allow_patterns=CHECK_FILES)
    model = WhisperModel(folder, device="cpu", compute_type="int8", cpu_threads=1, local_files_only=True)
    segments, _ = model.transcribe(io.BytesIO(sys.stdin.buffer.read()), language=language, beam_size=3,
                                   temperature=0, condition_on_previous_text=False, without_timestamps=True)
    send({"heard": " ".join(s.text.strip() for s in segments)})


def verify_reference(wave, sr: int, prepared: str, language: str) -> None:
    """Une seule vérification par nouvel extrait, avant sa mise en cache.
    Le texte de la voix vient de Reverb, avec les nombres déjà développés."""
    import io
    import soundfile as sf
    from reverb_tts.text import prepare_text

    python = os.environ.get("WHISPER_PYTHON") or "/opt/whisper/bin/python"
    buf = io.BytesIO()
    sf.write(buf, wave, sr, format="WAV", subtype="PCM_16")
    try:
        result = subprocess.run([python, "-I", os.path.abspath(__file__), "--hear-reference=" + language],
                                input=buf.getvalue(), capture_output=True, check=True, timeout=90,
                                env={**os.environ, "CUDA_VISIBLE_DEVICES": "", "OMP_NUM_THREADS": "1"})
        heard = json.loads(result.stdout)["heard"]
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as exc:
        raise ValueError("contrôle de la référence indisponible (vérifier Whisper Tiny et WHISPER_PYTHON)") from exc
    if not isinstance(heard, str) or not heard or not reference_matches(prepared, prepare_text(heard, language)):
        raise ValueError("le texte de la référence ne correspond pas assez à la voix entendue")


# ------------------------------------------------------------------ audio


def fade_edges(x, sr: int, seconds: float = FADE_SEC):
    import numpy as np

    n = min(round(seconds * sr), len(x) // 2)
    if n > 0:
        ramp = np.linspace(0.0, 1.0, n, dtype=np.float32)
        x[:n] *= ramp
        x[-n:] *= ramp[::-1]
    return x


def prepare_reference(x, sr: int):
    """Sépare la fin du modèle vocal de la première syllabe à synthétiser."""
    import numpy as np

    # Ne pas prélever la suite du replay, qui peut contenir un autre mot.
    return np.pad(fade_edges(x, sr), (0, round(sr * REF_TAIL_MS / 1000)))


def cut_reference(path: str, start: float, end: float, sr: int):
    """Samples float32 mono à `sr` de [start, end] du fichier, coupé exactement (ffmpeg)."""
    import numpy as np

    cmd = ["ffmpeg", "-nostdin", "-v", "error", "-ss", f"{start:.4f}", "-t", f"{end - start:.4f}", "-i", path,
           "-vn", "-ac", "1", "-ar", str(sr), "-f", "f32le", "-"]
    p = subprocess.run(cmd, capture_output=True)
    if p.returncode != 0:
        raise RuntimeError("ffmpeg : " + p.stderr.decode("utf-8", "replace").strip()[-200:])
    x = np.frombuffer(p.stdout, dtype=np.float32).copy()
    return x


DEEP_FILTER = os.environ.get("DEEP_FILTER_BIN", "deep-filter")
# Version du nettoyage, dans l'empreinte des voix : un changement re-clone.
CLEAN = "deepfilter3-v5"
RAW = "raw-v5"


def denoise(x, sr: int):
    """Voix seule de l'extrait (foule, musique, sifflet retirés) par
    DeepFilterNet 3 ; `None` si le binaire manque ou échoue."""
    import shutil
    import tempfile

    import numpy as np

    if not shutil.which(DEEP_FILTER):
        return None
    with tempfile.TemporaryDirectory(prefix="bl-ref-") as d:
        src, out = os.path.join(d, "ref.wav"), os.path.join(d, "out")
        # DeepFilterNet travaille à 48 kHz.
        p = subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-f", "f32le", "-ar", str(sr), "-ac", "1", "-i", "-",
                            "-ar", "48000", "-c:a", "pcm_s16le", src], input=x.astype(np.float32).tobytes(), capture_output=True)
        if p.returncode != 0:
            return None
        p = subprocess.run([DEEP_FILTER, "--compensate-delay", "-o", out, src], capture_output=True)
        res = os.path.join(out, "ref.wav")
        if p.returncode != 0 or not os.path.isfile(res):
            log("nettoyage de la référence impossible : " + p.stderr.decode("utf-8", "replace").strip()[-200:])
            return None
        p = subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-i", res, "-ac", "1", "-ar", str(sr), "-f", "f32le", "-"],
                           capture_output=True)
        if p.returncode != 0:
            return None
        y = np.frombuffer(p.stdout, dtype=np.float32).copy()
    return y if len(y) >= len(x) * 0.9 else None


@lru_cache(maxsize=6)
def k_response(sr, n):
    """Réponse des deux filtres de pondération K de l'UIT-R BS.1770.

    Paramétrisation en fréquence de libebur128 pour traiter le mono à 24 kHz
    sans le rééchantillonner ni appliquer la coloration à la piste livrée.
    """
    import numpy as np

    k = np.tan(np.pi * 1681.974450955533 / sr)
    q = k / 0.7071752369554196
    v = 10 ** (3.999843853973347 / 20)
    m = v ** 0.4996667741545416 * q
    a = [1 + k * k + q, 2 * (k * k - 1), 1 + k * k - q]
    b = [v + k * k + m, 2 * (k * k - v), v + k * k - m]
    k = np.tan(np.pi * 38.13547087602444 / sr)
    q = k / 0.5003270373238773
    c = np.array([1 + k * k + q, 2 * (k * k - 1), 1 + k * k - q]) / (1 + k * k + q)
    return np.fft.rfft(np.convolve(b, [1, -2, 1]), n) / np.fft.rfft(np.convolve(a, c), n)


def loudness_blocks(x, sr):
    """Énergie K sur 400 ms tous les 100 ms. Adapter la fenêtre aux interjections."""
    import numpy as np

    hop = round(sr * 0.1)
    frames = max(4, len(x) // hop)
    # La marge laisse mourir la réponse du filtre sans repli sur le début.
    n = 1 << (max(4 * hop, len(x)) + 2 * hop - 1).bit_length()
    y = np.fft.irfft(np.fft.rfft(x, n) * k_response(sr, n), n)[:frames * hop]
    energy = np.mean(y.reshape(frames, hop) ** 2, axis=1)
    blocks = np.convolve(energy, [0.25] * 4, "valid")
    # Une interjection de 150 ms ne doit pas être amplifiée comme si elle
    # contenait aussi les 250 ms de zéros ajoutées pour la mesure.
    if len(x) < 4 * hop:
        blocks *= 4 * hop / max(1, len(x))
    return blocks


def integrated(blocks):
    """Seuil absolu de -70 LUFS puis seuil relatif de -10 LU."""
    import numpy as np

    active = blocks[blocks > 10 ** ((-70 + 0.691) / 10)]
    if not len(active):
        return -np.inf
    return -0.691 + 10 * np.log10(active[active > 0.1 * active.mean()].mean())


def voice_contour(x, sr, blocks, loudness):
    """Rapprocher doucement les passages forts et faibles, sans relever les respirations."""
    import numpy as np

    deviation = 10 * np.log10(np.maximum(blocks, 1e-14)) - 0.691 - loudness
    # Fenêtre très calme ou silencieuse : pas de remontée du bruit de fond.
    db = np.clip(-0.65 * deviation, -5, 6) * np.clip((deviation + 24) / 8, 0, 1)
    db = np.convolve(np.pad(db, 2, mode="edge"), np.array([1, 2, 3, 2, 1]) / 9, "valid")
    times = (2 + np.arange(len(db))) * round(0.1 * sr)
    return x * np.interp(np.arange(len(x)), times, 10 ** (db / 20))


def tame_peaks(x, sr):
    """Limiter une crête localement, sans écrêtage ni décalage temporel."""
    import numpy as np

    if np.max(np.abs(x)) <= PEAK_MAX:
        return x
    hop = max(1, round(sr / 1000))
    indices = np.arange(0, len(x), hop)
    peaks = np.maximum.reduceat(np.abs(x), indices)
    reduction = np.maximum(0, 1 - PEAK_MAX / np.maximum(peaks, PEAK_MAX))
    # Les deux bords de chaque milliseconde protègent sa plus forte crête.
    required = np.maximum(np.append(reduction, 0), np.insert(reduction, 0, 0))
    t = np.arange(len(required))
    # Anticipation de 6 ms puis retour progressif en 90 ms pour 6 dB.
    release = t / 180
    attack = t / 12
    envelope = np.maximum.accumulate(required + release) - release
    envelope = np.maximum.accumulate((envelope - attack)[::-1])[::-1] + attack
    return x * np.interp(np.arange(len(x)), t * hop, 1 - envelope)


def normalize(x, sr: int):
    """Volume perçu constant entre les voix. L'accentuation agit sur la prosodie."""
    import numpy as np

    if not len(x):
        return x
    blocks = loudness_blocks(x, sr)
    loudness = integrated(blocks)
    if not np.isfinite(loudness) or loudness < -55:
        return tame_peaks(x, sr).astype(np.float32)
    if len(blocks) >= 4:
        x = voice_contour(x, sr, blocks, loudness)
        loudness = integrated(loudness_blocks(x, sr))
    # Repartir du même signal si le limiteur a réduit le niveau perçu.
    # Sept essais au maximum, le plus souvent un ou deux. Le plafond de
    # gain interdit de relever démesurément une prise défectueuse.
    gain = VOICE_LUFS - loudness
    for _ in range(7):
        y = tame_peaks(x * 10 ** (min(30, gain) / 20), sr)
        delta = VOICE_LUFS - integrated(loudness_blocks(y, sr))
        if abs(delta) < 0.04 or gain >= 30 or not np.isfinite(delta):
            break
        gain += delta
    return y.astype(np.float32)


def speech_bounds(x, sr: int) -> tuple[int, int]:
    """Repérer le son utile par trames de 10 ms, sans confondre un clic,
    un décalage continu ou quelques valeurs non finies avec de la parole."""
    import numpy as np

    step = max(1, sr // 100)
    if len(x) < 12 * step or not np.isfinite(x).all():
        raise ValueError("audio vide, trop court ou non fini")
    frames = x[:len(x) // step * step].reshape(-1, step)
    # L'écart type écarte la composante continue. Seuil relatif pour les
    # voix douces, avec un plancher absolu pour ne pas amplifier du silence.
    levels = np.std(frames, axis=1, dtype=np.float64)
    threshold = max(0.0003, float(np.percentile(levels, 95)) * 0.015)
    active = np.flatnonzero(levels >= threshold)
    if len(active) < max(7, len(frames) * 0.10):
        raise ValueError("audio muet ou trop peu de parole")
    return int(active[0]) * step, (int(active[-1]) + 1) * step


def voiced_fraction(x, sr: int) -> float:
    """Part de trames où une hauteur de voix se distingue du fond.
    Une rafale d'applaudissements peut varier autant qu'une phrase. Mesurer
    aussi la périodicité entre 65 et 400 Hz, sur le son AVANT nettoyage.
    DeepFilterNet peut lui-même donner une périodicité au bruit de salle."""
    import numpy as np

    hop = sr // 50
    window = 2 * hop
    if len(x) < window or hop < 1:
        return 0.0
    frames = np.lib.stride_tricks.sliding_window_view(x, window)[::hop]
    frames = frames.astype(np.float64)
    frames -= frames.mean(axis=1, keepdims=True)
    power = np.mean(frames**2, axis=1)
    active = frames[power > max(1e-6, np.percentile(power, 90) * 0.003)]
    if not len(active):
        return 0.0
    # Autocorrélation normalisée sur la partie commune à chaque décalage.
    spectrum = np.fft.rfft(active, n=2 * window, axis=1)
    corr = np.fft.irfft(np.abs(spectrum) ** 2, axis=1)
    lags = np.arange(round(sr / 400), round(sr / 65))
    energy = np.cumsum(np.pad(active**2, ((0, 0), (1, 0))), axis=1)
    scale = np.sqrt(energy[:, window - lags] * (energy[:, -1:] - energy[:, lags]))
    scores = (corr[:, lags] / np.maximum(scale, 1e-8)).max(axis=1)
    return float(np.count_nonzero(scores > 0.55) / len(frames))


def check_reference(x, sr: int, original=None) -> None:
    """Écarter les défauts qui se répéteraient sur tout le match.
    Ce contrôle du signal complète la détection des locuteurs en amont."""
    import numpy as np

    raw = x if original is None else original
    # Un bip, un sifflet ou des acclamations continues peuvent dépasser
    # le seuil de silence. Exiger un contraste de 6 dB dans l'extrait
    # utile, avant ET après le filtre, qui peut donner du relief au bruit.
    step = max(1, sr // 100)
    for signal in ((x,) if raw is x else (raw, x)):
        first, last = speech_bounds(signal, sr)
        if last - first < len(signal) * 0.5:
            raise ValueError("référence trop peu parlée")
        if np.mean(np.abs(signal) >= 0.999) > 0.01:
            raise ValueError("référence saturée")
        levels = np.std(signal[first:last].reshape(-1, step), axis=1, dtype=np.float64)
        low, high = np.percentile(levels, [20, 90])
        if high < 0.001 or high < 2 * low:
            raise ValueError("référence trop faible ou bruit continu")
    if voiced_fraction(raw, sr) < 0.15:
        raise ValueError("référence couverte par le bruit de fond")


def checked_take(generated, sr: int, text: str):
    """Ne retirer que les silences aux extrémités, en protégeant les
    consonnes faibles. Les pauses au milieu de la phrase restent intactes."""
    import numpy as np

    audio = np.asarray(generated, dtype=np.float32).reshape(-1)
    first, last = speech_bounds(audio, sr)
    audio = audio[max(0, first - round(0.04 * sr)):last + round(0.07 * sr)]
    # Tolérance large. Un score très court à l'écrit prend plusieurs
    # secondes à dire (« 101-99 »). Ne jamais couper la fin d'un nombre.
    letters = sum(c.isalpha() for c in text)
    weight = len(text) + 4 * sum(c.isdigit() for c in text)
    if len(audio) / sr < letters / 42:
        raise ValueError("prise incomplète")
    if len(audio) / sr > max(1.5, 4.0 * weight / 15.0):
        raise ValueError("prise anormalement longue")
    return audio


_SHOT_RATIO = re.compile(r"(?<![\d/])(\d{1,2})\s*/\s*(\d{1,2})(?![\d/])")
_SHOOTING = re.compile(
    r"\b(?:tirs?|shoots?|lancers?|tentatives?|réussite|de loin|à (?:deux|trois|[23]) points|"
    r"derrière l.arc|dans le jeu|à mi-distance|du parquet|de près|sur la ligne)\b", re.I)
_QUARTER = re.compile(
    r"\b(premier|deuxième|troisième|quatrième|dernier|[1-4](?:er|e|ème))\s+quart[- ‑]temps\b", re.I)
_SPOKEN_NAMES = (
    # Avec l'orthographe imprimée, les voix françaises lisent parfois le
    # « j » à la française et les « c » comme des « k » ou des « s ».
    (re.compile(r"\bJoki[cć]\b", re.I), "Yokitch"),
    (re.compile(r"\bDon[cč]i[cć]\b", re.I), "Dontchitch"),
    # Les voix françaises ont tendance à dire « Tatom » et « Moré ».
    # N'intervenir que sur les graphies complètes du commentaire français.
    (re.compile(r"\bTatum\b", re.I), "Téteum"),
    (re.compile(r"\bMurray\b", re.I), "Meurry"),
    (re.compile(r"\bWembanyama\b", re.I), "Ouèmbanyama"),
    (re.compile(r"\bCeltics\b", re.I), "Sèltiks"),
    # « Stephen » se prononce différemment selon les personnes.
    (re.compile(r"\bStephen\s+Curry\b", re.I), "Stèfeun Curry"),
    (re.compile(r"\bShai\b", re.I), "Chèye"),
)


def spoken_french(text: str, slot: float = 0.0) -> str:
    """Lever les ambiguïtés propres au basket avant le traitement de
    Reverb (Verbalis lit par exemple « 2/3 » comme « deux tiers »)."""
    if "/" in text:
        def attempts(m):
            made, total = m.groups()
            before, after = text[:m.start()], text[m.end():]
            if before.rstrip().endswith("/") or after.lstrip().startswith("/"):
                return m[0]  # date, même si les barres sont espacées
            if re.match(r"\s+(?:du match|du temps|de la saison|du terrain)\b", after, re.I):
                return m[0]
            if 0 < int(total) and int(made) <= int(total) and (
                _SHOOTING.search(text) or re.search(r"\b(?:est|sont|passe) à\s*$", before, re.I)
            ):
                return f"{made} sur {total}"
            return m[0]
        text = _SHOT_RATIO.sub(attempts, text)
    for pattern, spoken in _SPOKEN_NAMES:
        text = pattern.sub(spoken, text)
    # Éviter la confusion sonore fréquente entre « quart-temps » et « carton ».
    text = _QUARTER.sub(r"\1 quart", text)
    if not 0 < slot < 2.2:
        text = re.sub(r"\bOKC\b", "Oklahoma City", text)
    # Pour un décompte isolé et très court, annoncer simplement le temps
    # restant. Ne jamais retirer le sujet d'une proposition plus longue.
    if 0 < slot < 1.65:
        text = re.sub(r"^Il reste (\d+(?:[.,]\d+)? secondes?)[.!]?$", r"\1 !", text)
    text = re.sub(r"\b(\d+)\s*pts?\b", lambda m: m[1] + (" point" if m[1] == "1" else " points"), text)
    return text


def french_prompt(text: str, slot: float = 0.0) -> str:
    """Préparer une réplique française pour la prise initiale et ses reprises."""
    spoken = spoken_french(text, slot)
    # Reverb peut tronquer le dernier mot d’un fragment sans ponctuation.
    # Un point donne au moteur une fin de phrase, sans ajouter de silence
    # au montage ni changer le sous-titre. Garder les mots isolés, scores
    # et intentions déjà ponctuées tels quels.
    if spoken and spoken[-1].isalpha() and any(c.isspace() for c in spoken):
        return spoken + "."
    return spoken


# ------------------------------------------------------------------ worker


class Worker:
    def __init__(self, args):
        import torch

        self.cache_dir = args.cache_dir
        if self.cache_dir:
            os.makedirs(self.cache_dir, exist_ok=True)
        want = args.device
        if want == "cuda":
            try:
                ok = torch.cuda.is_available()
            except Exception as e:
                log(f"GPU inutilisable ({e}) : repli sur le processeur")
                ok = False
            if not ok:
                log("aucun GPU CUDA visible : repli sur le processeur")
                want = "cpu"
        self.device = want
        path = fetch(None)
        from reverb_tts import TTS

        t = time.time()
        # Dossier local du modèle : rien à vérifier en ligne ; le codec vient du cache.
        self.tts = TTS.from_pretrained(path, variant=variant(), device=self.device)
        self.sr = int(self.tts.sample_rate)
        log(f"modèle chargé sur {self.device} en {time.time() - t:.1f} s (variante {variant()}, {self.sr} Hz)")
        self.voices = {}  # key -> Voice
        self.prints = {}  # key -> empreinte de la voix clonée (None pour une voix prédéfinie)

    # -- cache disque
    def disk_path(self, key: str):
        return os.path.join(self.cache_dir, key + ".pt") if self.cache_dir else None

    def disk_load(self, key: str, fp: dict):
        p = self.disk_path(key)
        if not p or not os.path.isfile(p):
            return None
        import torch
        from reverb_tts.text import prepare_text
        from reverb_tts.tts import Voice

        try:
            d = torch.load(p, map_location="cpu", weights_only=True)
            if d.get("fp") != fp or d.get("model") != MODEL:
                return None
            check_codes(d["codes"])
            if d["language"] != fp["language"] or d["text"] != prepare_text(fp["text"], fp["language"]):
                return None
            return Voice(d["codes"].long(), d["text"], d["language"], d.get("speech_frames"))
        except Exception as e:
            log(f"cache de la voix {key} illisible ({e}) : recalcul")
            return None

    def disk_save(self, key: str, voice, fp: dict) -> None:
        import torch

        p = self.disk_path(key)
        if not p:
            return
        try:
            torch.save({"codes": voice.codes.to(torch.int16), "text": voice.text, "language": voice.language,
                        "speech_frames": voice.speech_frames, "fp": fp, "model": MODEL}, p + ".part")
            os.replace(p + ".part", p)
        except Exception as e:
            log(f"cache de la voix {key} non écrit ({e})")

    # -- opérations
    @staticmethod
    def key_of(req: dict) -> str:
        key = req.get("key")
        if not isinstance(key, str) or not KEY_RE.match(key):
            raise ValueError("invalid key")
        return key

    @staticmethod
    def number(req: dict, name: str) -> float:
        v = req.get(name)
        if isinstance(v, bool) or not isinstance(v, (int, float)) or v != v or v in (float("inf"), float("-inf")):
            raise ValueError(f"invalid {name}")
        return float(v)

    def op_voice(self, req: dict) -> dict:
        import shutil

        key = self.key_of(req)
        file = req.get("file")
        if not isinstance(file, str) or not os.path.isfile(file):
            raise ValueError("file not found")
        start, end = self.number(req, "start"), self.number(req, "end")
        text = (req.get("text") or "").strip() if isinstance(req.get("text"), str) else ""
        if not text:
            raise ValueError("empty text")
        language = req.get("language") or "en"
        if start < 0 or end <= start:
            raise ValueError("invalid range")
        if end - start < REF_MIN or end - start > REF_MAX:
            raise ValueError(f"reference must last {REF_MIN:.0f} to {REF_MAX:.0f} s, got {end - start:.1f} s")
        st = os.stat(file)
        fp = {"file": os.path.abspath(file), "size": st.st_size, "mtime": st.st_mtime_ns,
              "start": round(start, 4), "end": round(end, 4), "text": text, "language": language, "variant": variant(),
              "clean": CLEAN if shutil.which(DEEP_FILTER) else RAW, "tail_ms": REF_TAIL_MS,
              "check": (CHECK_REVISION, 1)}
        if self.prints.get(key) == fp and key in self.voices:
            v = self.voices[key]
            return {"ok": True, "duration": round(v.duration, 3), "cached": True}
        v = self.disk_load(key, fp)
        if v is not None:
            self.voices[key], self.prints[key] = v, fp
            log(f"voix {key} rechargée du cache disque")
            return {"ok": True, "duration": round(v.duration, 3), "cached": True}
        x = cut_reference(file, start, end, self.sr)
        if len(x) < (end - start) * self.sr * 0.90:
            raise ValueError("reference audio too short after cut")
        original = x
        y = denoise(x, self.sr)
        if y is None:
            log(f"voix {key} : référence NON nettoyée (deep-filter absent ou en échec) : le bruit de fond sera cloné")
            fp["clean"] = RAW
        else:
            x = y
        # Une référence muette ou tronquée dégraderait toutes les répliques
        # du match. Son rejet permet au serveur d'essayer un autre extrait.
        check_reference(x, self.sr, original)
        if end - start > REF_WARN:
            log(f"voix {key} : référence de {end - start:.1f} s (idéal 3 à 10 s)")
        clip = prepare_reference(x, self.sr)
        t = time.time()
        for attempt in range(2):
            v = self.tts.voice(clip, text, language=language, sample_rate=self.sr)
            try:
                check_codes(v.codes)
                break
            except ValueError as exc:
                if attempt:
                    raise
                log(f"{key} : {exc}, nouvel encodage de l'extrait")
        verify_reference(x, self.sr, v.text, language)
        self.voices[key], self.prints[key] = v, fp
        self.disk_save(key, v, fp)
        log(f"voix {key} clonée ({v.duration:.1f} s de référence) en {time.time() - t:.1f} s")
        return {"ok": True, "duration": round(v.duration, 3)}

    def op_preset(self, req: dict) -> dict:
        key = self.key_of(req)
        gender = req.get("gender")
        if gender not in ("male", "female"):
            raise ValueError("gender must be male or female")
        name = f"fr_{gender}_standard"
        self.voices[key] = self.tts.preset_voice(name)
        self.prints[key] = None
        return {"ok": True, "name": name}

    def op_synth_batch(self, req: dict) -> dict:
        lines = req.get("lines")
        if not isinstance(lines, list) or not 1 <= len(lines) <= 8:
            raise ValueError("invalid batch")
        texts, voices = [], []
        for line in lines:
            voice = self.voices.get(self.key_of(line))
            if voice is None:
                raise ValueError("unknown voice")
            text = line.get("text")
            if not isinstance(text, str) or not text.strip():
                raise ValueError("empty text")
            slot = self.number(line, "slot") if "slot" in line else 0
            texts.append(french_prompt(text.strip(), slot))
            voices.append(voice)
        start = time.monotonic()
        if len(lines) == 1:
            takes = [self.op_synth(lines[0])]
        else:
            waves = self.tts.generate(texts, voices, language="fr")
            if len(waves) != len(lines):
                raise RuntimeError("incomplete synthesis batch")
            takes = [self.op_synth(line, wave) for line, wave in zip(lines, waves)]
        durations = [take["duration"] for take in takes]
        log(f"{len(lines)} répliques, {sum(durations):.2f} s de voix en {time.monotonic() - start:.2f} s")
        return {"ok": True, "durations": durations, "retakes": sum(take["retaken"] for take in takes)}

    def op_synth(self, req: dict, generated=None) -> dict:
        import soundfile as sf

        key = self.key_of(req)
        text = req.get("text")
        text = text.strip() if isinstance(text, str) else ""
        if not text:
            raise ValueError("empty text")
        out = req.get("out")
        if not isinstance(out, str) or not out:
            raise ValueError("invalid out")
        v = self.voices.get(key)
        if v is None:
            raise ValueError("unknown voice")
        language = req.get("language") or "fr"
        slot = self.number(req, "slot") if "slot" in req else 0
        if language == "fr":
            text = french_prompt(text, slot)
        t = time.time()
        single = generated is None
        if single:
            generated = self.tts.generate(text, v, language=language)
        retaken = False
        try:
            audio = checked_take(generated, self.sr, text)
        except ValueError as exc:
            log(f"{key} : {exc}, nouvelle prise")
            audio = checked_take(self.tts.generate(text, v, language=language), self.sr, text)
            retaken = True
        # Le montage absorbe les petits écarts. Une seconde prise bornée
        # évite de pousser systématiquement le tempo à sa limite (1,30).
        seconds = len(audio) / self.sr
        if not retaken and slot > 0 and seconds > max(1.15 * slot, slot + 0.12):
            # La durée demandée à Reverb comprend aussi les bords silencieux
            # (~0,2 s), alors que « seconds » est mesuré après leur retrait.
            target = max(seconds / 1.16, slot - 0.055) + 0.20
            try:
                take = self.tts.generate(text, v, language=language, duration=target)
                take = checked_take(take, self.sr, text)
                if 0.80 * len(audio) <= len(take) < len(audio):
                    audio = take
                    retaken = True
            except Exception as exc:
                log(f"{key} : première prise conservée ({exc})")
        took = time.time() - t
        # Retour au zéro aux deux bords, sans déplacer ni raccourcir la réplique.
        audio = normalize(fade_edges(audio, self.sr, OUTPUT_FADE_SEC), self.sr)
        os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
        part = out + ".part"
        try:
            sf.write(part, audio, self.sr, subtype="PCM_16", format="WAV")
            os.replace(part, out)
        finally:
            if os.path.exists(part):
                os.unlink(part)
        dur = len(audio) / self.sr
        if single:
            log(f"{key} : {dur:.2f} s de voix en {took:.1f} s ({took / dur:.2f}× le temps réel)")
        return {"ok": True, "duration": round(dur, 3), "sample_rate": self.sr, "retaken": retaken}

    def op_drop(self, req: dict) -> dict:
        key = self.key_of(req)
        self.voices.pop(key, None)
        self.prints.pop(key, None)
        p = self.disk_path(key)
        if p:
            for f in (p, p + ".part"):
                try:
                    os.unlink(f)
                except FileNotFoundError:
                    pass
                except OSError as e:
                    log(f"cache de {key} non supprimé ({e})")
        return {"ok": True}

    def handle(self, req: dict) -> dict:
        op = req.get("op")
        fn = {"voice": self.op_voice, "preset": self.op_preset, "synth": self.op_synth,
              "synth_batch": self.op_synth_batch, "drop": self.op_drop}.get(op)
        if fn is None:
            raise ValueError(f"unknown op {op!r}")
        return fn(req)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--device", default="cuda", choices=["cuda", "cpu"])
    ap.add_argument("--download-root", default="")
    ap.add_argument("--cache-dir", default="")
    ap.add_argument("--download-only", action="store_true")
    ap.add_argument("--hear-reference", help=argparse.SUPPRESS)
    args = ap.parse_args()
    if args.download_root:
        os.makedirs(args.download_root, exist_ok=True)
        # Avant tout import de huggingface_hub : le cache du modèle.
        os.environ["HF_HUB_CACHE"] = args.download_root
        os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")
    if args.hear_reference:
        hear_reference(args.hear_reference)
        return 0
    if args.download_only:
        try:
            fetch(lambda done, total: send({"event": "progress", "done": done, "total": total}), include_check=True)
        except Exception as e:
            log(traceback.format_exc())
            send({"event": "error", "error": str(e)})
            return 1
        send({"event": "downloaded"})
        return 0
    try:
        w = Worker(args)
    except Exception as e:
        log("chargement impossible : " + traceback.format_exc())
        send({"event": "error", "error": str(e)})
        return 1
    # 0 désactive le protocole par lots, 1 garde le calage sur CPU.
    size = os.environ.get("VOICE_BATCH_SIZE", "4")
    size = int(size) if re.fullmatch(r"[0-8]", size) else 4
    send({"event": "ready", "device": w.device, "model": MODEL, "sample_rate": w.sr,
          "batch_size": size if w.device == "cuda" else min(size, 1)})
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        rid = None
        try:
            req = json.loads(line)
            if not isinstance(req, dict):
                raise ValueError("request must be an object")
            rid = req.get("id")
            res = w.handle(req)
            send({"id": rid, **res})
        except Exception as e:
            if not isinstance(e, ValueError):
                log(traceback.format_exc())
            else:
                log(f"requête refusée : {e}")
            send({"id": rid, "ok": False, "error": str(e) or e.__class__.__name__})
    return 0


if __name__ == "__main__":
    sys.exit(main())
