"""
Test de bout en bout de scripts/voice_worker.py (modèle réel, processeur).
Lent (téléchargement du modèle au premier passage, 1 à 3 min) : non lancé par la CI.

  VOICE_TEST_PY=/chemin/vers/python-avec-reverb-tts \
  VOICE_TEST_AUDIO=/chemin/replay.ogg VOICE_TEST_START=70.6 VOICE_TEST_END=78.9 \
  VOICE_TEST_TEXT="Transcription exacte de l'extrait." \
  [VOICE_TEST_ROOT=/dossier/des/modèles] python3 scripts/tests/test_voice_worker.py -v
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

WORKER = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "voice_worker.py")
PY = os.environ.get("VOICE_TEST_PY")
AUDIO = os.environ.get("VOICE_TEST_AUDIO")


class Proc:
    def __init__(self, root, cache):
        self.p = subprocess.Popen([PY, "-I", WORKER, "--device", "cpu", "--download-root", root, "--cache-dir", cache],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.n = 0
        self.ready = self.read()

    def read(self):
        return json.loads(self.p.stdout.readline())

    def call(self, op, **kw):
        self.n += 1
        self.p.stdin.write(json.dumps({"id": self.n, "op": op, **kw}) + "\n")
        self.p.stdin.flush()
        r = self.read()
        assert r["id"] == self.n, r
        return r

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=30)


@unittest.skipUnless(PY and AUDIO, "VOICE_TEST_PY et VOICE_TEST_AUDIO requis")
class VoiceWorker(unittest.TestCase):
    def test_protocole(self):
        import soundfile as sf

        tmp = tempfile.mkdtemp()
        root = os.environ.get("VOICE_TEST_ROOT") or os.path.join(tmp, "models")
        cache = os.path.join(tmp, "cache")
        ref = dict(file=AUDIO, start=float(os.environ["VOICE_TEST_START"]), end=float(os.environ["VOICE_TEST_END"]),
                   text=os.environ["VOICE_TEST_TEXT"], language="en")
        w = Proc(root, cache)
        self.assertEqual(w.ready["event"], "ready")
        self.assertEqual(w.ready["sample_rate"], 24000)
        r = w.call("voice", key="m1-s0", **ref)
        self.assertTrue(r["ok"], r)
        self.assertGreater(r["duration"], 1)
        out = os.path.join(tmp, "out", "line-0001.wav")
        r = w.call("synth", key="m1-s0", text="Il reste deux minutes à jouer.", language="fr", out=out)
        self.assertTrue(r["ok"], r)
        self.assertEqual(r["sample_rate"], 24000)
        info = sf.info(out)
        self.assertAlmostEqual(info.duration, r["duration"], delta=0.01)
        self.assertLessEqual(info.duration, 4 * 30 / 15)
        self.assertFalse(os.path.exists(out + ".part"))
        # préréglage
        r = w.call("preset", key="m1-s1", gender="female")
        self.assertEqual(r, {"id": r["id"], "ok": True, "name": "fr_female_standard"})
        self.assertTrue(w.call("synth", key="m1-s1", text="Oui.", language="fr", out=os.path.join(tmp, "p.wav"))["ok"])
        # erreurs sans quitter
        self.assertEqual(w.call("synth", key="inconnue", text="x", language="fr", out=out + "2")["error"], "unknown voice")
        self.assertFalse(w.call("synth", key="m1-s0", text="  ", language="fr", out=out + "2")["ok"])
        self.assertFalse(w.call("voice", key="m1-s9", **{**ref, "file": "/nope.ogg"})["ok"])
        self.assertFalse(w.call("voice", key="m1-s9", **{**ref, "end": ref["start"] + 0.2})["ok"])
        self.assertFalse(w.call("voice", key="../x", **ref)["ok"])
        self.assertFalse(w.call("bogus")["ok"])
        w.close()
        # redémarrage : la voix revient du cache disque, sans recalcul
        self.assertTrue(os.path.isfile(os.path.join(cache, "m1-s0.pt")))
        w = Proc(root, cache)
        r = w.call("voice", key="m1-s0", **ref)
        self.assertTrue(r["ok"] and r.get("cached"), r)
        r = w.call("voice", key="m1-s0", **{**ref, "end": ref["end"] - 0.5})  # autre extrait : recalcul
        self.assertTrue(r["ok"] and not r.get("cached"), r)
        self.assertTrue(w.call("drop", key="m1-s0")["ok"])
        self.assertFalse(os.path.exists(os.path.join(cache, "m1-s0.pt")))
        self.assertEqual(w.call("synth", key="m1-s0", text="x", language="fr", out=out)["error"], "unknown voice")
        w.close()


if __name__ == "__main__":
    unittest.main()
