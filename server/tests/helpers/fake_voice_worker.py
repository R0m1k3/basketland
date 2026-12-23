#!/usr/bin/env python3
"""Faux worker de voix (même protocole que scripts/voice_worker.py).

Chaque requête reçue est recopiée telle quelle dans $FAKE_LOG ; la synthèse
écrit un sinus WAV mono 24 kHz dont la durée dépend du texte (0,06 s par
caractère, au moins 0,4 s). Un texte contenant « ECHEC » échoue ; une
référence dont le texte contient « REFUS » est refusée.
"""
import json
import math
import os
import struct
import sys
import wave

args = sys.argv[1:]
log = os.environ.get("FAKE_LOG")
SR = 24000
voices = {}


def send(o):
    sys.stdout.write(json.dumps(o, ensure_ascii=False) + "\n")
    sys.stdout.flush()


if log:
    with open(log + ".env", "w") as f:
        json.dump({"argv": args, "pid": os.getpid()}, f)
print("[voix] chargement du faux modèle", file=sys.stderr, flush=True)
if "--download-only" in args:
    send({"event": "downloaded"})
    sys.exit(0)
def synth(req):
    key, text = req["key"], req["text"]
    if key not in voices:
        raise ValueError("unknown voice")
    if "ECHEC" in text:
        raise ValueError("synthèse impossible")
    dur = max(0.4, 0.06 * len(text))
    hz = voices[key]["hz"]
    with wave.open(req["out"], "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        n = int(dur * SR)
        w.writeframes(b"".join(
            struct.pack("<h", int(8000 * math.sin(2 * math.pi * hz * i / SR))) for i in range(n)))
    return dur


batch = os.environ.get("FAKE_VOICE_BATCH")
send({"event": "ready", "device": "cpu", "model": "fake-reverb", "sample_rate": SR,
      "batch_size": 4 if batch in ("yes", "fail") else 0})

for line in sys.stdin:
    if log:
        with open(log, "a") as f:
            f.write(line if line.endswith("\n") else line + "\n")
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    op, key = req.get("op"), req.get("key")
    rid = req.get("id")  # chaque réponse reprend l'id de la requête (protocole JsonWorker)

    def send(o, rid=rid):
        sys.stdout.write(json.dumps({"id": rid, **o}, ensure_ascii=False) + "\n")
        sys.stdout.flush()

    try:
        if op == "voice":
            if "REFUS" in req.get("text", ""):
                send({"ok": False, "error": "référence refusée"})
                continue
            voices[key] = {"hz": 180 + 40 * len(voices)}
            send({"ok": True, "duration": req["end"] - req["start"]})
        elif op == "preset":
            if key == "SANS_REPONSE":
                continue
            voices[key] = {"hz": 120 if req.get("gender") == "male" else 240}
            send({"ok": True, "name": req.get("gender", "male") + "-1"})
        elif op == "synth":
            send({"ok": True, "duration": synth(req), "sample_rate": SR})
        elif op == "synth_batch":
            if batch == "fail":
                raise ValueError("batch failed")
            send({"ok": True, "durations": [synth(row) for row in req["lines"]]})
        elif op == "drop":
            voices.pop(key, None)
            send({"ok": True})
        else:
            send({"ok": False, "error": f"opération inconnue : {op}"})
    except Exception as e:  # noqa: BLE001
        send({"ok": False, "error": str(e)})
