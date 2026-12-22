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
  l'extrait brut sert (signalé dans le journal). La voix (codes du codec + transcription) reste
  en mémoire et, avec `--cache-dir`, dans `<cache-dir>/<key>.pt` avec une
  empreinte (fichier : chemin, taille, date ; start, end, texte) : un `voice`
  identique après redémarrage recharge le fichier sans recalcul.
- `preset` : voix française fournie avec le modèle (fr_male_standard /
  fr_female_standard), pour les voix qu'on ne peut pas cloner.
- `synth` : clé inconnue → ok:false, error "unknown voice" (le serveur renvoie
  alors `voice` ou `preset`). Le wav (mono, 16 bits) est écrit en `<out>.part`
  puis renommé. La cible RMS varie de −20 à −18 dBFS selon l’emphase de la VO
  (0, 1 ou 2), avec une crête maximale de −1 dBFS. Le paramètre « slot » donne
  le temps disponible en secondes pour la réplique.
  Garde-fous : texte vide → erreur ; sortie plafonnée à 4 × (caractères / 15) s
  (coupée avec un fondu de sortie, signalé par `"truncated": true`).
- `drop` : oublie la voix (mémoire ET fichier du cache disque).
- `--download-only` : télécharge les modèles (Reverb-TTS, codec, voix
  prédéfinies) puis {"event": "downloaded"} et quitte ; progression
  {"event": "progress", "done": octets, "total": octets} toutes les 5 s.
  Sans lui, le modèle est téléchargé au premier usage (jamais au build).

stdout ne porte QUE le protocole ; les journaux vont sur stderr.
Variables : VOICE_VARIANT (fp32|fp16|int8|int4, défaut int8 : poids téléchargés
dans cette précision, convertis au chargement).
"""
import argparse
import fnmatch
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
LOCK = threading.Lock()
KEY_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
FADE_SEC = 0.02
REF_TAIL_MS = 120
OUTPUT_FADE_SEC = 0.006
TARGET_RMS = 10 ** (-20 / 20)
PEAK_MAX = 10 ** (-1 / 20)
REF_MIN, REF_WARN, REF_MAX = 1.0, 12.0, 20.0
MIN_TEXT_SEC = 1.0  # plancher du plafond de durée, pour les très courts textes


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


def fetch(on_progress=None) -> str:
    """
    Télécharge (si besoin) les fichiers du modèle et du codec dans le cache
    (`--download-root`, via HF_HUB_CACHE) et rend le dossier local du modèle.
    Une marque `.basketland-complet` n'est posée qu'après un téléchargement
    allé au bout : sans elle (téléchargement interrompu) on reprend.
    """
    from huggingface_hub import HfApi, constants, snapshot_download

    paths, todo = [], []
    for repo, rev, patterns in sources():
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
CLEAN = "deepfilter3"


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


def normalize(x, emphasis=0):
    """Conserver un peu du relief de la VO sans dépasser la crête PEAK_MAX."""
    import numpy as np

    peak = float(np.abs(x).max()) if len(x) else 0.0
    if peak < 1e-4:
        return x
    rms = float(np.sqrt(np.mean(x**2)))
    # La ponctuation pilote l'intonation de Reverb. Retrouver aussi l'écart de
    # niveau entre analyse, montée et action forte, sans reproduire la foule.
    boost_db = {1: 1.0, 2: 2.0}.get(emphasis, 0.0)
    target = TARGET_RMS * 10 ** (boost_db / 20)
    gain = min(target / max(rms, 1e-6), PEAK_MAX / peak)
    return (x * gain).astype(np.float32)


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
        import torch
        from reverb_tts.tts import Voice

        p = self.disk_path(key)
        if not p or not os.path.isfile(p):
            return None
        try:
            d = torch.load(p, map_location="cpu", weights_only=True)
            if d.get("fp") != fp or d.get("model") != MODEL:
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
        import torch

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
              "clean": CLEAN, "tail_ms": REF_TAIL_MS}
        if self.prints.get(key) == fp and key in self.voices:
            v = self.voices[key]
            return {"ok": True, "duration": round(v.duration, 3), "cached": True}
        v = self.disk_load(key, fp)
        if v is not None:
            self.voices[key], self.prints[key] = v, fp
            log(f"voix {key} rechargée du cache disque")
            return {"ok": True, "duration": round(v.duration, 3), "cached": True}
        x = cut_reference(file, start, end, self.sr)
        if len(x) < REF_MIN * self.sr * 0.9:
            raise ValueError("reference audio too short after cut")
        y = denoise(x, self.sr)
        if y is None:
            log(f"voix {key} : référence NON nettoyée (deep-filter absent ou en échec) : le bruit de fond sera cloné")
            fp["clean"] = "none"
        else:
            x = y
        if end - start > REF_WARN:
            log(f"voix {key} : référence de {end - start:.1f} s (idéal 3 à 10 s)")
        x = prepare_reference(x, self.sr)
        t = time.time()
        v = self.tts.voice(x, text, language=language, sample_rate=self.sr)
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
            texts.append(text.strip())
            voices.append(voice)
        start = time.monotonic()
        if len(lines) == 1:
            durations = [self.op_synth(lines[0])["duration"]]
        else:
            waves = self.tts.generate(texts, voices, language="fr")
            if len(waves) != len(lines):
                raise RuntimeError("incomplete synthesis batch")
            durations = [self.op_synth(line, wave)["duration"]
                         for line, wave in zip(lines, waves)]
        log(f"{len(lines)} répliques, {sum(durations):.2f} s de voix en {time.monotonic() - start:.2f} s")
        return {"ok": True, "durations": durations}

    def op_synth(self, req: dict, generated=None) -> dict:
        import numpy as np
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
        t = time.time()
        single = generated is None
        if single:
            generated = self.tts.generate(text, v, language=language)
        audio = np.asarray(generated, dtype=np.float32).reshape(-1)
        if len(audio) == 0 or not np.isfinite(audio).all():
            raise RuntimeError("synthesis produced no usable audio")
        limit = max(MIN_TEXT_SEC, 4.0 * len(text) / 15.0)
        truncated = len(audio) / self.sr > limit
        # Le montage absorbe les petits écarts. Une seconde prise bornée
        # évite de pousser systématiquement le tempo à sa limite (1,30).
        slot = self.number(req, "slot") if "slot" in req else 0
        seconds = len(audio) / self.sr
        if not truncated and slot > 0 and seconds > max(1.15 * slot, slot + 0.12):
            target = max(seconds / 1.16, slot - 0.055) + 0.20
            if target < seconds:
                try:
                    take = self.tts.generate(text, v, language=language, duration=target)
                    take = np.asarray(take, dtype=np.float32).reshape(-1)
                    if 0.80 * len(audio) <= len(take) < len(audio) and np.isfinite(take).all():
                        audio = take
                except Exception as exc:
                    log(f"{key} : première prise conservée ({exc})")
        took = time.time() - t
        if truncated:
            log(f"{key} : {len(audio) / self.sr:.1f} s pour {len(text)} caractères, coupé à {limit:.1f} s")
            audio = audio[: int(limit * self.sr)].copy()
            n = min(int(0.05 * self.sr), len(audio))
            audio[-n:] *= np.linspace(1.0, 0.0, n, dtype=np.float32)
        # Retour au zéro aux deux bords, sans déplacer ni raccourcir la réplique.
        audio = fade_edges(normalize(audio, req.get("emphasis", 0)), self.sr, OUTPUT_FADE_SEC)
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
        res = {"ok": True, "duration": round(dur, 3), "sample_rate": self.sr}
        if truncated:
            res["truncated"] = True
        return res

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
    args = ap.parse_args()
    if args.download_root:
        os.makedirs(args.download_root, exist_ok=True)
        # Avant tout import de huggingface_hub : le cache du modèle.
        os.environ["HF_HUB_CACHE"] = args.download_root
        os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")
    if args.download_only:
        try:
            fetch(lambda done, total: send({"event": "progress", "done": done, "total": total}))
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
