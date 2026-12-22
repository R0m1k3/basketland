"""Protocole réel du worker Reverb, sans modèle ni dépendance native."""
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import voice_worker as worker


class Wave:
    def __init__(self, ticks, valid=True):
        self.ticks = ticks
        self.valid = valid

    def reshape(self, size):
        return self

    def __len__(self):
        return self.ticks

    def all(self):
        return self.valid


def write(path, audio, sr, **kwargs):
    Path(path).write_text(str(len(audio)))


class VoiceBatch(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.w = worker.Worker.__new__(worker.Worker)
        self.w.sr = 100
        self.w.voices = {"a": "A", "b": "B"}
        self.w.tts = Mock()
        self.lines = [
            {"text": "Il marque !", "key": "a", "slot": 1.5, "out": tmp.name + "/a.wav"},
            {"text": "Et le rebond !", "key": "b", "slot": 2, "out": tmp.name + "/b.wav"},
        ]
        numpy = SimpleNamespace(asarray=lambda v, dtype: v, float32=float, isfinite=lambda v: v)
        modules = {"numpy": numpy, "soundfile": SimpleNamespace(write=write)}
        self.fade = Mock(side_effect=lambda audio, sr, seconds: audio)
        for p in (patch.dict(sys.modules, modules), patch.object(worker, "normalize", lambda x, emphasis: x),
                  patch.object(worker, "fade_edges", self.fade)):
            p.start()
            self.addCleanup(p.stop)

    def batch(self):
        return self.w.handle({"op": "synth_batch", "lines": self.lines})["durations"]

    def test_order_and_single_inference(self):
        generate = self.w.tts.generate
        generate.return_value = [Wave(100), Wave(180)]
        self.assertEqual(self.batch(), [1, 1.8])
        self.assertEqual(self.fade.call_count, 2)
        generate.assert_called_once_with(["Il marque !", "Et le rebond !"], ["A", "B"], language="fr")
        self.assertEqual([Path(l["out"]).read_text() for l in self.lines], ["100", "180"])

    def test_only_overlong_line_retried(self):
        generate = self.w.tts.generate
        generate.side_effect = [[Wave(210), Wave(205)], Wave(185)]
        self.assertEqual(self.batch(), [1.85, 2.05])
        self.assertEqual(generate.call_count, 2)
        self.assertEqual(generate.call_args.args, ("Il marque !", "A"))
        self.assertIn("duration", generate.call_args.kwargs)

    def test_bad_second_take_keeps_original(self):
        for take in [Wave(25), Wave(220), Wave(185, False), RuntimeError("model")]:
            self.w.tts.generate.side_effect = [[Wave(210), Wave(100)], take]
            self.assertEqual(self.batch(), [2.1, 1])

    def test_unknown_voice_and_partial_output(self):
        self.w.tts.generate.return_value = [Wave(100)]
        with self.assertRaises(RuntimeError):
            self.batch()
        self.w.voices.clear()
        with self.assertRaisesRegex(ValueError, "unknown voice"):
            self.batch()


class VoiceEdges(unittest.TestCase):
    def setUp(self):
        try:
            import numpy as np
        except ImportError:
            self.skipTest("NumPy absent")
        self.np = np

    def test_energy_follows_the_original_call_without_clipping(self):
        np = self.np
        x = np.sin(np.arange(24000, dtype=np.float32) * 0.1)
        for level in (0, 1, 2):
            y = worker.normalize(x, level)
            self.assertAlmostEqual(20 * np.log10(np.sqrt(np.mean(y ** 2))), -20 + level, places=4)
            self.assertEqual(len(y), len(x))
        x[0] = 100
        self.assertLessEqual(np.max(np.abs(worker.normalize(x, 2))), worker.PEAK_MAX + 1e-6)

    def test_reference_has_silent_tail(self):
        for sr in (16000, 24000):
            x = self.np.ones(sr, dtype=self.np.float32)
            y = worker.prepare_reference(x, sr)
            self.assertEqual(len(y), sr + round(sr * 0.120))
            self.assertEqual(y[0], 0)
            self.assertEqual(y[sr // 2], 1)
            self.assertFalse(y[sr - 1:].any())
            self.assertEqual(y.dtype, self.np.float32)

    def test_short_output_fade_preserves_speech_and_timing(self):
        for size in (0, 20, 24000):
            x = self.np.ones(size, dtype=self.np.float32)
            y = worker.fade_edges(x, 24000, worker.OUTPUT_FADE_SEC)
            self.assertEqual(len(y), size)
            if size:
                self.assertEqual((y[0], y[-1]), (0, 0))
                self.assertEqual(y[size // 2], 1)
            if size > 300:
                self.assertTrue((y[144:-144] == 1).all())


if __name__ == "__main__":
    unittest.main()
