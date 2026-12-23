"""Banc vocal local, sans replay ni voix d'une personne réelle.

Avec le Python de Reverb : python -I scripts/bench_voice.py DOSSIER_NEUF
Le répertoire contient une prise par WAV et le bilan détaillé dans takes.jsonl.
"""
import argparse
import json
import os
from pathlib import Path
import random
import sys
import time


# Texte à afficher, créneau disponible (secondes), emphase de la VO.
CASES = [
    ("Les Celtics s'imposent 112-104 à Denver.", 3.2, 1),
    ("Brown est à 6/8 aux tirs et 2/3 de loin.", 3.0, 0),
    ("Un 12-2 pour les Nuggets !", 1.65, 2),
    ("Ils sont à 48,5 % à trois points.", 2.8, 0),
    ("Il reste 8 minutes et 20 secondes dans le premier quart-temps.", 2.8, 0),
    ("Jokic prend le rebond, et Murray marque à trois points !", 2.9, 2),
    ("Les Lakers mènent de 3 points face aux Warriors.", 2.7, 0),
    ("LeBron James trouve Davis dans la raquette.", 2.5, 0),
    ("Stephen Curry à trois points… Et ça rentre !", 2.7, 2),
    ("Quelle défense de Wembanyama !", 1.45, 2),
    ("C'est raté !", 0.9, 1),
    ("Temps mort !", 0.75, 2),
    ("Le MVP de la NBA.", 1.4, 0),
    ("OKC mène 101 à 99.", 1.7, 1),
    ("Un 3 contre 2 pour Boston.", 1.75, 1),
    ("Il reste 2,4 secondes.", 1.28, 1),
    ("Oui !", 0.45, 2),
    ("Attention au pick-and-roll, il défend beaucoup trop bas.", 3.5, 0),
    ("Derrick White ressort pour Jaylen Brown.", 2.2, 0),
    ("Et un lancer franc supplémentaire pour le numéro 23.", 2.7, 0),
]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--device", choices=["cpu", "cuda"], default=os.getenv("VOICE_DEVICE", "cpu"))
    parser.add_argument("--voice", choices=["male", "female", "clone", "all"], default="all")
    parser.add_argument("--seed", type=int, default=1047)
    parser.add_argument("--download-root", type=Path, default=Path(os.getenv("MODELS_DIR", "/data/models")) / "voice")
    args = parser.parse_args()
    if args.output.exists():
        parser.error("Choisissez un nouveau dossier pour conserver les prises précédentes.")
    os.environ["HF_HUB_CACHE"] = str(args.download_root)
    os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import voice_worker
    import soundfile as sf
    import numpy as np
    import torch

    args.cache_dir = None
    worker = voice_worker.Worker(args)
    args.output.mkdir(parents=True)
    voices = ["male", "female", "clone"] if args.voice == "all" else [args.voice]
    errors = 0
    with (args.output / "takes.jsonl").open("x", encoding="utf-8") as log:
        for voice in voices:
            if voice == "clone":
                ref = "He takes it up the floor, finds the open man, and that's a beautiful pass on the break."
                source = worker.tts.generate(ref, worker.tts.preset_voice("en_male_narrator_1"),
                                             language="en", seed=383)
                path = args.output / "reference-en.wav"
                sf.write(path, source, worker.sr)
                worker.op_voice(dict(key=voice, language="en", text=ref, file=str(path),
                                     start=0, end=len(source) / worker.sr))
            else:
                worker.op_preset(dict(key=voice, gender=voice))
            retakes = late = valid = 0
            for idx, (text, slot, emphasis) in enumerate(CASES):
                seed = (args.seed + idx) % 2**32
                random.seed(seed)
                np.random.seed(seed)
                torch.manual_seed(seed)
                wav = args.output / f"{voice}-{idx:02d}.wav"
                row = dict(idx=idx, text=text, slot=slot, emphasis=emphasis, v=voice, seed=seed)
                start = time.monotonic()
                try:
                    take = worker.op_synth(dict(key=voice, text=text, slot=slot, emphasis=emphasis, out=str(wav)))
                    signal, rate = sf.read(wav)
                    peak = float(np.max(np.abs(signal)))
                    if rate != worker.sr or not 0.01 < peak < 0.90:
                        raise ValueError(f"Signal inattendu, crête {peak:.3f} à {rate} Hz")
                    row.update(take, peak=peak)
                    valid += 1
                    retakes += int(take["retaken"])
                    late += int(take["duration"] / 1.30 > slot + 0.01)
                except Exception as exc:
                    row.update(error=str(exc))
                    errors += 1
                row["elapsed"] = round(time.monotonic() - start, 3)
                print(json.dumps(row, ensure_ascii=False), file=log, flush=True)
            print(f"{voice} — prises valides {valid}/{len(CASES)}, reprises retenues {retakes}, "
                  f"débordements de plus de 10 ms à ×1,30 {late}.", flush=True)
    return int(errors > 0)


if __name__ == "__main__":
    sys.exit(main())
