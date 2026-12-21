"""Tests hors réseau, sans modèle ni GPU. Le worker redirige stdout à l'import."""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import whisper_worker as worker


class SpeakerTurns(unittest.TestCase):
    def test_change_without_pause_and_overlapping_speech(self):
        labels = [1] * 100 + [4] * 40 + [2] * 100 + [3] * 100
        events = list(worker.boundaries(labels, 0.0))
        self.assertEqual([e[2] for e in events], [True, False, False])
        self.assertAlmostEqual(events[0][1] - events[0][0], 40 * 270 / 16000)
        self.assertEqual(list(worker.boundaries([1] * 120 + [2] * 4 + [1] * 80, 0)), [])

    def test_do_not_feed_mixed_audio_to_embedder(self):
        words = [{"start": i / 2, "end": (i + 1) / 2} for i in range(8)]
        regions = ([1.0, 3.0], [(2.0, 3.0)])
        self.assertEqual(worker.segmented_turns(words, *regions), [[0, 1], [1, 2], [3, 4]])
        audio = [1] * 32000 + [99] * 16000 + [2] * 16000
        with patch.object(worker, "voice_regions", return_value=regions), patch.object(
            worker, "voice_embedder", return_value=lambda samples: [max(samples)]
        ):
            turns = worker.voice_turns(audio, words)
        self.assertEqual([t.get("emb") for t in turns], [[1], [1], None, [2]])
        self.assertTrue(turns[2]["overlap"])

    def test_disabled_keeps_previous_segmentation(self):
        words = [{"start": 0.0, "end": 1.0}, {"start": 1.1, "end": 2.0}]
        with patch.dict(worker.os.environ, {"COMMENTARY_SEGMENTATION": "0"}), patch.object(
            worker, "voice_embedder", return_value=lambda samples: [1.0]
        ):
            turns = worker.voice_turns([0.0] * 32000, words)
        self.assertEqual(len(turns), 1)
        self.assertEqual(turns[0]["end"], 2.0)


if __name__ == "__main__":
    unittest.main()
