#!/usr/bin/env python3
"""
Transcription embarquée dans le conteneur BasketLand : NVIDIA Parakeet TDT
0.6B v3 (`--engine parakeet`, exécuté par ONNX Runtime via onnx-asr, sans NeMo
ni PyTorch ; moteur choisi par défaut par le serveur) ou faster-whisper
(Whisper : moteur par défaut DU SCRIPT sans `--engine`, et repli du serveur
quand Parakeet ne se charge pas).

Processus de travail piloté par le serveur (server/src/media/local_ai.rs)
via stdin/stdout, une requête JSON par ligne :
  → {"id": 1, "file": "/data/…/chunk-000.ogg", "language": "en", "prompt": "…", "hotwords": "…"}
  ← {"id": 1, "ok": true, "result": { verbose_json façon API OpenAI }}
Avec `"voices": true`, le résultat porte aussi `voices` : l'empreinte de la
voix de chaque prise de parole (voir `voice_turns`), pour reconnaître les
commentateurs et donner une couleur à chacun.
Le modèle n'est chargé qu'une fois pour tout le match ; le serveur arrête le
processus à la fin de la transcription, ce qui libère la mémoire du GPU pour
la traduction.

Parakeet rend le même résultat que Whisper (segments, mots horodatés,
empreintes de voix), avec le même découpage par la détection de parole
(Silero VAD de faster-whisper, mêmes réglages `WHISPER_VAD_*`). `prompt` et
`hotwords` n'ont pas d'équivalent chez Parakeet (onnx-asr n'a ni amorce ni
biais de mots) : ils sont ignorés, les noms des joueurs sont corrigés après
coup par le serveur (correction par l'effectif).

stdout ne porte QUE le protocole ; les journaux vont sur stderr.
"""
import argparse
import json
import os
import sys
import traceback

# Canal du protocole : une copie de stdout, prise avant que stdout ne soit
# renvoyé sur stderr (ONNX Runtime écrit certaines erreurs de fournisseur sur
# stdout, ce qui casserait le protocole).
_PROTO = os.fdopen(os.dup(1), "w", encoding="utf-8")
os.dup2(2, 1)
sys.stdout = sys.stderr


TAG = "[whisper]"


def log(msg: str) -> None:
    print(f"{TAG} {msg}", file=sys.stderr, flush=True)


def send(obj: dict) -> None:
    _PROTO.write(json.dumps(obj, ensure_ascii=False) + "\n")
    _PROTO.flush()


def whisper_cpu_threads() -> int:
    """Ne pas demander à CTranslate2 plus de fils qu'OpenMP ne peut en créer.
    L'image fixe OMP_THREAD_LIMIT=1 pour Tesseract. Avec cette limite et le
    nombre automatique, Whisper int8 peut répéter un symbole sur tout le son.
    Sans plafond, laisser CTranslate2 déterminer le nombre de fils (0)."""
    try:
        limit = int(os.environ.get("OMP_THREAD_LIMIT", "0"))
    except ValueError:
        return 0
    if limit <= 0:
        return 0
    try:
        requested = int(os.environ.get("OMP_NUM_THREADS", "4").split(",")[0])
    except ValueError:
        requested = 4
    return min(limit, requested if requested > 0 else 4)


def load_model(name: str, device: str, compute_type: str, download_root: str):
    from faster_whisper import WhisperModel

    def make(dev: str, ct: str):
        return WhisperModel(name, device=dev, compute_type=ct, download_root=download_root or None,
                            cpu_threads=whisper_cpu_threads() if dev == "cpu" else 0)

    if device in ("auto", "cuda"):
        try:
            import ctranslate2

            if ctranslate2.get_cuda_device_count() > 0:
                # float16 : pleine précision du modèle (~1,6 Go de VRAM pour
                # turbo, ~3 Go pour large-v3) ; int8_float16 (WHISPER_COMPUTE_TYPE)
                # économise la moitié de la mémoire, au prix d'un peu de justesse.
                return make("cuda", "float16" if compute_type == "auto" else compute_type), "cuda"
            if device == "cuda":
                log("aucun GPU CUDA visible : repli sur le processeur")
        except Exception as e:  # bibliothèques CUDA absentes ou pilote trop ancien
            log(f"GPU inutilisable ({e}) : repli sur le processeur")
    return make("cpu", "int8" if compute_type == "auto" else compute_type), "cpu"


def env_float(name: str, default: float, lo: float, hi: float) -> float:
    try:
        return max(lo, min(hi, float(os.environ.get(name) or default)))
    except ValueError:
        log(f"{name} invalide : {default} utilisé")
        return default


def vad_parameters() -> dict:
    """
    Détection de la parole (Silero VAD) réglée pour un commentaire sportif :
    la voix est couverte par le public et la musique, le seuil par défaut
    (0,5) écarte des passages entiers comme « pas de parole ».
    `WHISPER_VAD_THRESHOLD` (0,35) : probabilité de parole minimale ;
    `WHISPER_VAD_MIN_SILENCE_MS` (1000) : silence qui sépare deux passages ;
    `WHISPER_VAD_PAD_MS` (400) : marge gardée autour de chaque passage.
    """
    return {
        "threshold": env_float("WHISPER_VAD_THRESHOLD", 0.35, 0.05, 0.95),
        "min_silence_duration_ms": int(env_float("WHISPER_VAD_MIN_SILENCE_MS", 1000, 100, 10000)),
        "speech_pad_ms": int(env_float("WHISPER_VAD_PAD_MS", 400, 0, 2000)),
    }


def batch_size_for(device: str) -> int:
    """
    Taille des lots du mode « batched » de faster-whisper
    (`WHISPER_BATCH_SIZE`, 0 par défaut : mode séquentiel).

    Les passages de parole repérés par le VAD sont transcrits par lots au lieu
    d'un par un : bien plus rapide sur GPU, même modèle. MAIS faster-whisper
    1.2.1 désactive alors `hallucination_silence_threshold` (forcé à None dans
    BatchedInferencePipeline.transcribe) et ne retente pas d'autres
    températures : la protection contre les phrases inventées pendant les
    pauses (« Thank you »…) disparaît. Donc à activer en connaissance de cause
    (p. ex. 8 sur GPU) ; `auto` : 8 sur carte NVIDIA, 0 sur processeur.
    """
    raw = (os.environ.get("WHISPER_BATCH_SIZE") or "0").strip().lower()
    if raw == "auto":
        return 8 if device == "cuda" else 0
    try:
        return max(0, min(64, int(raw)))
    except ValueError:
        log(f"WHISPER_BATCH_SIZE invalide ({raw}) : mode séquentiel")
        return 0


# ---------------------------------------------------------------- voix
# Qui parle ? Chaque prise de parole (mots de Whisper regroupés, coupés aux
# respirations) reçoit une EMPREINTE de voix : un vecteur de 256 nombres
# calculé par un petit modèle de reconnaissance du locuteur (WeSpeaker
# ResNet34, VoxCeleb, ONNX, ~26 Mo, sur le processeur). Deux prises de
# parole d'une même personne ont des empreintes proches (cosinus ~0,6),
# celles de deux personnes différentes non (~0,1 à 0,2). Le serveur regroupe
# ensuite ces empreintes sur tout le match (src/media/voices.rs).

VOICE_REPO = "Wespeaker/wespeaker-voxceleb-resnet34-LM"
VOICE_FILE = "voxceleb_resnet34_LM.onnx"
VOICE_REVISION = "f0c48c298fd835726c27956a5d617bad7115627e"
SR = 16000
# Prise de parole : mots séparés de moins de 0,5 s, 4 s au plus (au-delà,
# découpée : un changement de voix sans pause reste repérable).
TURN_GAP = 0.5
TURN_MAX = 4.0
# Fenêtre minimale d'une empreinte : 1 s autour d'une prise de parole courte.
EMBED_MIN = 1.0


def _mel_banks(n_mels: int = 80, n_fft: int = 512, low: float = 20.0, high: float = 8000.0):
    import numpy as np

    def mel(f):
        return 1127.0 * np.log(1.0 + f / 700.0)

    pts = np.linspace(mel(low), mel(high), n_mels + 2)
    m = mel(np.arange(n_fft // 2 + 1) * SR / n_fft)
    banks = np.zeros((n_mels, n_fft // 2 + 1), np.float64)
    for i in range(n_mels):
        lo, c, hi = pts[i], pts[i + 1], pts[i + 2]
        banks[i] = np.maximum(0.0, np.minimum((m - lo) / (c - lo), (hi - m) / (hi - c)))
    return banks


def fbank(x):
    """
    Bancs de filtres Mel (80) façon Kaldi, comme à l'entraînement du modèle :
    trames de 25 ms tous les 10 ms, pré-accentuation 0,97, fenêtre de Povey,
    logarithme, moyenne de chaque bande retirée. `None` si moins d'une trame.
    """
    import numpy as np

    n = 1 + (len(x) - 400) // 160
    if n < 1:
        return None
    idx = np.arange(400)[None, :] + 160 * np.arange(n)[:, None]
    f = x[idx].astype(np.float64) * 32768.0
    f -= f.mean(axis=1, keepdims=True)
    f = np.concatenate([f[:, :1] * 0.03, f[:, 1:] - 0.97 * f[:, :-1]], axis=1)
    f *= _WINDOW
    power = np.abs(np.fft.rfft(f, 512)) ** 2
    e = np.log(np.maximum(power @ _BANKS.T, 1.1920929e-07)).astype(np.float32)
    return e - e.mean(axis=0, keepdims=True)


_BANKS = None
_WINDOW = None


class VoiceEmbedder:
    def __init__(self):
        global _BANKS, _WINDOW
        import numpy as np
        import onnxruntime as ort
        from huggingface_hub import hf_hub_download

        _BANKS = _mel_banks()
        _WINDOW = (0.5 - 0.5 * np.cos(2 * np.pi * np.arange(400) / 399)) ** 0.85
        path = hf_hub_download(VOICE_REPO, VOICE_FILE, revision=VOICE_REVISION)
        opts = ort.SessionOptions()
        # Tâche de fond sur le NAS : deux cœurs au plus.
        opts.intra_op_num_threads = 2
        opts.inter_op_num_threads = 1
        self.session = ort.InferenceSession(path, opts, providers=["CPUExecutionProvider"])

    def __call__(self, x):
        import numpy as np

        feats = fbank(x)
        if feats is None:
            return None
        e = self.session.run(None, {"feats": feats[None]})[0][0]
        norm = float(np.linalg.norm(e))
        return e / norm if norm > 0 else None


_embedder = None
_embedder_failed = False


def voice_embedder():
    """Modèle chargé au premier usage ; une panne (hors ligne…) n'empêche pas la transcription."""
    global _embedder, _embedder_failed
    if _embedder is None and not _embedder_failed:
        try:
            _embedder = VoiceEmbedder()
            log("empreintes de voix prêtes")
        except Exception as e:
            _embedder_failed = True
            log(f"empreintes de voix indisponibles ({e}) : sous-titres sans couleur par commentateur")
    return _embedder


def turns_of(words) -> list:
    """Prises de parole [(début, fin)] : mots proches regroupés, 4 s au plus."""
    turns = []
    for w in words:
        if turns and w["start"] - turns[-1][1] < TURN_GAP and w["end"] - turns[-1][0] <= TURN_MAX:
            turns[-1][1] = max(turns[-1][1], w["end"])
        else:
            turns.append([w["start"], w["end"]])
    return turns


# Les trois numéros de pyannote sont locaux à une fenêtre de 10 s.
# On ne garde que les coupures et les zones de parole simultanée.
_SEGMENTER = None
_SEGMENT_FAILED = False


def voice_regions(audio):
    global _SEGMENTER, _SEGMENT_FAILED
    if _SEGMENT_FAILED or os.getenv("COMMENTARY_SEGMENTATION", "1").strip() == "0":
        return None
    try:
        import numpy as np
        import onnxruntime as ort

        if _SEGMENTER is None:
            import hashlib
            from pathlib import Path
            from huggingface_hub import hf_hub_download

            path = hf_hub_download(
                "onnx-community/pyannote-segmentation-3.0", "onnx/model.onnx",
                revision="733a93b6473d019a773298e08cefa686894b1854",
            )
            data = Path(path).read_bytes()
            if hashlib.sha256(data).hexdigest() != "057ee564753071c0b09b5b611648b50ac188d50846bff5f01e9f7bbf1591ea25":
                raise ValueError("modèle de segmentation inattendu")
            opts = ort.SessionOptions()
            opts.intra_op_num_threads = 2
            opts.inter_op_num_threads = 1
            _SEGMENTER = ort.InferenceSession(data, opts, providers=["CPUExecutionProvider"])
            log("segmentation des voix prête")
        cuts, mixed = [], []
        # 2 s de contexte de chaque côté. Les fenêtres ne partagent pas les identités.
        for pos in range(0, len(audio), 6 * SR):
            start = max(0, min(pos - 2 * SR, len(audio) - 10 * SR))
            x = audio[start:start + 10 * SR]
            if len(x) < 10 * SR:
                x = np.pad(x, (0, 10 * SR - len(x)))
            scores = _SEGMENTER.run(None, {"input_values": x[None, None, :]})[0][0]
            if scores.shape != (589, 7):
                raise ValueError("dimensions de segmentation inattendues")
            lo, hi = pos / SR, min(len(audio) / SR, pos / SR + 6)
            for a, b, overlap in boundaries(scores.argmax(axis=1), start / SR):
                if overlap:
                    if a < hi and b > lo:
                        mixed.append((max(a, lo), min(b, hi)))
                elif lo <= a < hi:
                    cuts.append(a)
        return cuts, mixed
    except Exception as exc:
        _SEGMENT_FAILED = True
        log(f"segmentation indisponible ({type(exc).__name__}), découpage par pauses")
        return None


def boundaries(labels, offset):
    """Trames de 270 échantillons, classes 1–3 seules et 4–6 à deux voix."""
    from itertools import groupby

    last, i = None, 0
    for label, run in groupby(labels):
        n = sum(1 for _ in run)
        a = offset + (i * 270 + 360) / SR
        i += n
        b = offset + (i * 270 + 360) / SR
        # L'ASR étire parfois la fin d'un mot jusqu'au mot suivant. Même
        # si le numéro local ne change pas, ne pas mélanger deux voix
        # séparées par une vraie pause dans la même empreinte. Couper au
        # milieu du silence préserve le début de « Jaylen Brown » quand
        # la reprise acoustique est détectée après le début du prénom.
        if label == 0 and n * 270 >= TURN_GAP * SR:
            if last is not None and i < len(labels):
                middle = (a + b) * 0.5
                yield middle, middle, False
            last = None  # ne pas couper également au premier phonème
        elif label >= 4 and n >= 7:
            yield a, b, True
        elif 1 <= label <= 3 and n >= 14:
            if last is not None and label != last:
                yield a, a, False
            last = label


def sentence_cuts(words, cuts, mixed):
    """Affiner les longues zones sans changement de voix détecté.

    Quand deux commentateurs enchaînent sans pause, une fenêtre fixe
    de quatre secondes peut emporter le prénom dit par le suivant.
    Dans les zones courtes, conserver le maximum de son pour reconnaître
    le timbre malgré la foule.
    """
    from bisect import bisect_right
    import re

    if len(words) < 2:
        return []
    limits = sorted(cuts + [x for pair in mixed for x in pair])
    extra = []
    for left, right in zip(words, words[1:]):
        token = left.get("word", "").strip().rstrip('"”’')
        if not token.endswith((".", "!", "?")) or re.fullmatch(
            r"(?:[A-Za-z]\.)+|(?:Jr|Sr|St|Dr|Mr|Mrs|Ms)\.", token
        ):
            continue
        point = (left["end"] + right["start"]) / 2
        slot = bisect_right(limits, point)
        start = limits[slot - 1] if slot else words[0]["start"]
        end = limits[slot] if slot < len(limits) else words[-1]["end"]
        # Une empreinte entière et deux prises assez longues pour être
        # identifiables. Ne pas redécouper au ras d'une limite acoustique.
        if end - start < TURN_MAX + 2 * EMBED_MIN or end - point < 0.35:
            continue
        if point - max(start, extra[-1] if extra else start) >= EMBED_MIN:
            extra.append(point)
    return extra


def segmented_turns(words, cuts, mixed):
    """Un mot entier à la fois. Une empreinte ne traverse jamais une zone mixte."""
    from bisect import bisect_right

    # Même sans pause, deux numéros locaux ne partagent pas d'empreinte.
    limits = sorted(cuts + [x for pair in mixed for x in pair])
    turns = []
    prev = None
    for w in words:
        mid = (w["start"] + w["end"]) * 0.5
        slot = bisect_right(limits, mid)
        if any(a <= mid < b for a, b in mixed):
            continue
        a = max(w["start"], limits[slot - 1]) if slot else w["start"]
        b = min(w["end"], limits[slot]) if slot < len(limits) else w["end"]
        if b <= a:
            continue
        if prev == slot and a - turns[-1][1] < TURN_GAP and b - turns[-1][0] <= TURN_MAX:
            turns[-1][1] = max(turns[-1][1], b)
        else:
            turns.append([a, b])
        prev = slot
    return turns


def voice_turns(audio, words) -> list:
    """`[{start, end, emb}]` : empreinte (arrondie au millième) de chaque prise de parole."""
    embed = voice_embedder()
    if embed is None:
        return []
    total = len(audio) / SR
    regions = voice_regions(audio) if words else None
    cuts, mixed = regions or ([], [])
    if regions is not None:
        cuts = cuts + sentence_cuts(words, cuts, mixed)
    turns = segmented_turns(words, cuts, mixed) if regions else turns_of(words)
    out = [{"start": round(a, 3), "end": round(b, 3), "overlap": True} for a, b in mixed]
    for start, end in turns:
        a, b = start, end
        if regions and (cuts or mixed):
            # Ne jamais ajouter au mot bref le son du voisin ou d’un chevauchement.
            if b - a < 0.35:
                continue
        elif b - a < EMBED_MIN:
            mid = (a + b) / 2
            a = max(0.0, min(mid - EMBED_MIN / 2, total - EMBED_MIN))
            b = min(total, a + EMBED_MIN)
        e = embed(audio[int(a * SR) : int(b * SR)])
        if e is not None:
            out.append({"start": round(start, 3), "end": round(end, 3), "emb": [round(float(v), 3) for v in e]})
    return sorted(out, key=lambda t: t["start"])


def to_verbose(segments, info) -> dict:
    segs = []
    words = []
    texts = []
    for s in segments:
        segs.append(
            {
                "id": s.id,
                "start": round(s.start, 3),
                "end": round(s.end, 3),
                "text": s.text,
                "avg_logprob": s.avg_logprob,
                "no_speech_prob": s.no_speech_prob,
                "compression_ratio": s.compression_ratio,
                "temperature": s.temperature,
            }
        )
        texts.append(s.text)
        for w in s.words or []:
            words.append({"word": w.word, "start": round(w.start, 3), "end": round(w.end, 3)})
    return {
        "task": "transcribe",
        "language": info.language,
        "duration": info.duration,
        "text": "".join(texts).strip(),
        "segments": segs,
        "words": words,
    }


# ---------------------------------------------------------------- Parakeet
# NVIDIA Parakeet TDT 0.6B v3 : transducteur FastConformer-TDT de 0,6
# milliard de paramètres (25 langues européennes, langue détectée seule),
# export ONNX `istupakov/parakeet-tdt-0.6b-v3-onnx` (révision figée), nom
# onnx-asr `nemo-parakeet-tdt-0.6b-v3`. Téléchargé au premier usage à côté des
# modèles Whisper (`--download-root`, /data/models/whisper), jamais dans
# l'image : dans un dossier ordinaire et non dans le cache Hugging Face, dont
# les liens symboliques font refuser par ONNX Runtime 1.24 à 1.31 les poids
# séparés (`encoder-model.onnx.data`) du modèle d'origine. Seuls les fichiers
# de la précision utilisée sont téléchargés. Sur carte NVIDIA : modèle
# d'origine (fp32, ≈ 2,5 Go) ; sur processeur : int8 (≈ 0,7 Go).
PARAKEET_REPO = "istupakov/parakeet-tdt-0.6b-v3-onnx"
PARAKEET_REVISION = "12905fe4f1766394867ef901b8ef4673a1f4fe2b"

# Passage de parole le plus long transcrit d'un bloc (s) : le VAD coupe
# au-delà, au silence le plus marqué.
PARAKEET_MAX_SPEECH_S = 20.0


def cuda_device_count() -> int:
    """Cartes NVIDIA visibles (CTranslate2, déjà là pour Whisper) ; 0 sans pilote."""
    try:
        import ctranslate2

        return ctranslate2.get_cuda_device_count()
    except Exception:
        return 0


def parakeet_providers(device: str):
    """Fournisseurs ONNX Runtime : carte NVIDIA si possible, sinon processeur.
    (onnxruntime-gpu annonce le fournisseur CUDA même sans carte : le nombre
    de cartes visibles décide.)"""
    import onnxruntime as rt

    if device in ("auto", "cuda"):
        if cuda_device_count() > 0:
            # cuBLAS, cuDNN, cuFFT, cuRAND et cudart viennent des paquets pip
            # nvidia-* de l'environnement : chargés avant la création des sessions.
            try:
                rt.preload_dlls(directory="")
            except Exception as e:  # bibliothèques absentes : le fournisseur CUDA échouera
                log(f"préchargement des bibliothèques CUDA impossible ({e})")
            if "CUDAExecutionProvider" in rt.get_available_providers():
                return ["CUDAExecutionProvider", "CPUExecutionProvider"], "cuda"
            log("fournisseur CUDA d'ONNX Runtime absent : repli sur le processeur")
        elif device == "cuda":
            log("aucun GPU CUDA visible : repli sur le processeur")
    return ["CPUExecutionProvider"], "cpu"


def parakeet_files(download_root: str, q) -> str:
    """Dossier local du modèle, complété au besoin (fichiers de la précision
    `q` seulement). Hors ligne avec les fichiers déjà là : on continue."""
    from huggingface_hub import snapshot_download

    base = download_root or os.path.join(os.environ.get("HF_HOME") or os.path.expanduser("~/.cache"), "parakeet")
    local = os.path.join(base, PARAKEET_REPO.replace("/", "--"))
    sfx = f".{q}" if q else ""
    patterns = ["config.json", "vocab.txt", f"encoder-model{sfx}.onnx*", f"decoder_joint-model{sfx}.onnx"]
    try:
        snapshot_download(PARAKEET_REPO, revision=PARAKEET_REVISION, local_dir=local, allow_patterns=patterns)
    except Exception as e:
        if not os.path.exists(os.path.join(local, f"encoder-model{sfx}.onnx")):
            raise
        log(f"vérification du modèle en ligne impossible ({e}) : fichiers locaux utilisés")
    return local


def parakeet_quantization(dev: str):
    """`PARAKEET_QUANTIZATION` : `auto` (fp32 sur carte NVIDIA, int8 sur
    processeur), `fp32`, `fp16` ou `int8`. `None` : fichiers d'origine (fp32)."""
    q = (os.environ.get("PARAKEET_QUANTIZATION") or "auto").strip().lower()
    if q == "auto":
        return "int8" if dev == "cpu" else None
    if q in ("fp16", "int8"):
        return q
    if q != "fp32":
        log(f"PARAKEET_QUANTIZATION invalide ({q}) : fp32")
    return None


def parakeet_batch_size() -> int:
    """Passages de parole transcrits ensemble (`PARAKEET_BATCH_SIZE`, 8)."""
    try:
        return max(1, min(64, int(os.environ.get("PARAKEET_BATCH_SIZE") or "8")))
    except ValueError:
        return 8


def parakeet_words(seg) -> list:
    """Mots d'un passage d'après ses jetons (SentencePiece) : un jeton qui
    commence par une espace ouvre un mot. Horodatages des jetons relatifs au
    passage ; fin d'un mot = fin de son dernier jeton si le modèle la donne,
    sinon début du mot suivant (ou fin du passage)."""
    tokens = list(seg.tokens or [])
    starts = list(seg.timestamps or [])
    ends = list(getattr(seg, "end_timestamps", None) or [])
    words = []
    for k, (tok, ts) in enumerate(zip(tokens, starts)):
        t0 = seg.start + float(ts)
        t1 = seg.start + float(ends[k]) if k < len(ends) and ends[k] is not None else None
        if not tok:
            continue
        if not words or tok.startswith(" "):
            words.append({"word": tok if tok.startswith(" ") else " " + tok, "start": t0, "end": t1})
        else:
            words[-1]["word"] += tok
            if t1 is not None:
                words[-1]["end"] = t1
    for i, w in enumerate(words):
        nxt = words[i + 1]["start"] if i + 1 < len(words) else seg.end
        end = w["end"] if w["end"] is not None else nxt
        w["end"] = round(max(w["start"], min(end, seg.end)), 3)
        w["start"] = round(w["start"], 3)
    return [w for w in words if w["word"].strip()]


def parakeet_verbose(segments, duration: float) -> dict:
    """Résultat façon verbose_json de Whisper (mêmes champs que `to_verbose`)."""
    segs, words, texts = [], [], []
    for s in segments:
        text = (s.text or "").strip()
        if not text:
            continue
        seg = {"id": len(segs), "start": round(s.start, 3), "end": round(s.end, 3), "text": " " + text}
        lp = [float(x) for x in (getattr(s, "logprobs", None) or [])]
        if lp:
            seg["avg_logprob"] = round(sum(lp) / len(lp), 4)
        segs.append(seg)
        texts.append(text)
        words.extend(parakeet_words(s))
    return {
        "task": "transcribe",
        "language": "en",
        "duration": duration,
        "text": " ".join(texts),
        "segments": segs,
        "words": words,
    }


class ParakeetEngine:
    """Parakeet par onnx-asr, passages de parole découpés par le VAD de faster-whisper."""

    def __init__(self, name: str, device: str, download_root: str):
        import numpy as np
        import onnx_asr

        providers, dev = parakeet_providers(device)
        q = parakeet_quantization(dev)
        os.environ.setdefault("HF_HUB_DISABLE_PROGRESS_BARS", "1")
        log(f"chargement de {name} ({q or 'fp32'}, {dev}) ; premier usage : téléchargement depuis Hugging Face")
        path = parakeet_files(download_root, q)
        self.asr = onnx_asr.load_model(name, path, quantization=q, providers=providers).with_timestamps()
        self.device = dev
        self.precision = q or "fp32"
        self.batch = parakeet_batch_size()
        # Essai à vide : une carte ou des bibliothèques CUDA inutilisables
        # échouent ici, au chargement (le serveur se replie alors sur
        # Whisper), et pas au premier tronçon du match.
        noise = (np.random.default_rng(0).standard_normal(SR) * 0.01).astype(np.float32)
        list(self.asr.recognize_segments(noise, [(0.0, 1.0)], batch_size=1))
        self._hotwords_logged = False

    def transcribe(self, audio, req: dict) -> dict:
        from faster_whisper.vad import VadOptions, get_speech_timestamps

        if req.get("hotwords") and not self._hotwords_logged:
            self._hotwords_logged = True
            log("effectif du match non transmis à Parakeet (pas de « hotwords ») : noms corrigés après coup par le serveur")
        opts = VadOptions(max_speech_duration_s=PARAKEET_MAX_SPEECH_S, **vad_parameters())
        total = len(audio) / SR
        spans = []
        for s in get_speech_timestamps(audio, opts, sampling_rate=SR):
            a, b = s["start"] / SR, min(s["end"] / SR, total)
            if b - a >= 0.05:
                spans.append((a, b))
        results = list(self.asr.recognize_segments(audio, spans, batch_size=self.batch)) if spans else []
        return parakeet_verbose(results, total)


def main() -> int:
    global TAG
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--device", default="auto")
    ap.add_argument("--compute-type", default="auto")
    ap.add_argument("--download-root", default="")
    ap.add_argument("--beam-size", type=int, default=5)
    ap.add_argument("--engine", default="whisper", choices=["whisper", "parakeet"])
    args = ap.parse_args()

    if args.engine == "parakeet":
        TAG = "[parakeet]"
        try:
            parakeet = ParakeetEngine(args.model, args.device, args.download_root)
        except Exception as e:
            send({"event": "error", "error": f"chargement de Parakeet ({args.model}) impossible : {e}"})
            traceback.print_exc()
            return 1
        send({"event": "ready", "device": parakeet.device, "model": args.model, "engine": "parakeet"})
        log(f"modèle {args.model} prêt sur {parakeet.device} ({parakeet.precision}), par lots de {parakeet.batch}")
        return serve(lambda audio, req: parakeet.transcribe(audio, req))

    try:
        model, device = load_model(args.model, args.device, args.compute_type, args.download_root)
    except Exception as e:
        send({"event": "error", "error": f"chargement du modèle {args.model} impossible : {e}"})
        traceback.print_exc()
        return 1
    batch_size = batch_size_for(device)
    engine = model
    if batch_size > 0:
        from faster_whisper import BatchedInferencePipeline

        engine = BatchedInferencePipeline(model=model)
    send({"event": "ready", "device": device, "model": args.model})
    log(
        f"modèle {args.model} prêt sur {device}"
        + (f", par lots de {batch_size}" if batch_size > 0 else ", séquentiel")
    )

    def whisper(audio, req: dict) -> dict:
        extra = {"batch_size": batch_size} if batch_size > 0 else {}
        segments, info = engine.transcribe(
            audio,
            language=req.get("language") or "en",
            initial_prompt=req.get("prompt") or None,
            # Effectif du match : les noms des joueurs sont bien mieux
            # reconnus (banc d'essai : noms justes 61 % -> 79 %).
            hotwords=req.get("hotwords") or None,
            word_timestamps=True,
            vad_filter=True,
            vad_parameters=vad_parameters(),
            beam_size=args.beam_size,
            # Évite qu'une hallucination se propage d'un segment au suivant.
            condition_on_previous_text=False,
            # Saute les silences de plus de 2 s où Whisper « invente »
            # (« Thank you », « I don't see you » pendant les pauses).
            hallucination_silence_threshold=2.0,
            **extra,
        )
        return to_verbose(list(segments), info)

    return serve(whisper)


def serve(transcribe) -> int:
    """Boucle du protocole : une requête par ligne de stdin, une réponse par ligne."""
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        req_id = None
        try:
            req = json.loads(line)
            req_id = req.get("id")
            # Son décodé une seule fois (16 kHz mono, comme le fait
            # faster-whisper) : il sert aussi aux empreintes de voix.
            from faster_whisper.audio import decode_audio

            audio = decode_audio(req["file"], sampling_rate=SR)
            result = transcribe(audio, req)
            if req.get("voices"):
                try:
                    result["voices"] = voice_turns(audio, result["words"])
                except Exception as e:  # jamais au prix de la transcription
                    log(f"empreintes de voix impossibles : {e}")
                    result["voices"] = []
            send({"id": req_id, "ok": True, "result": result})
        except Exception as e:
            traceback.print_exc()
            send({"id": req_id, "ok": False, "error": str(e)})
    return 0


if __name__ == "__main__":
    sys.exit(main())
