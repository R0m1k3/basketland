"""Tests hors réseau, sans modèle ni GPU. Le worker redirige stdout à l'import."""
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import whisper_worker as worker


class SpeakerTurns(unittest.TestCase):
    def test_whisper_respects_openmp_limit_on_cpu(self):
        from unittest.mock import Mock

        model = Mock()
        for env, expected in [
            ({}, 0),
            ({"OMP_THREAD_LIMIT": "1"}, 1),
            ({"OMP_THREAD_LIMIT": "1", "OMP_NUM_THREADS": "4"}, 1),
            ({"OMP_THREAD_LIMIT": "8", "OMP_NUM_THREADS": "2,1"}, 2),
            ({"OMP_THREAD_LIMIT": "1", "OMP_NUM_THREADS": "auto"}, 1),
            ({"OMP_THREAD_LIMIT": "bad"}, 0),
        ]:
            with self.subTest(env=env), patch.dict(worker.os.environ, env, clear=True), patch.dict(
                sys.modules, {"faster_whisper": model}
            ):
                _, device = worker.load_model("small", "cpu", "auto", "")
                self.assertEqual(device, "cpu")
                self.assertEqual(model.WhisperModel.call_args.kwargs["cpu_threads"], expected)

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

    def test_acoustic_pause_even_when_word_timestamps_touch(self):
        labels = [1] * 100 + [0] * 44 + [1] * 100
        change = [1] * 100 + [0] * 44 + [2] * 100
        for sample in [labels, change]:
            events = list(worker.boundaries(sample, 5))
            self.assertEqual(len(events), 1)
            mid = 5 + (122 * 270 + 360) / worker.SR
            self.assertEqual(events[0][2], False)
            self.assertAlmostEqual(events[0][0], mid)
            words = [
                {"word": "timeout.", "start": 5.2, "end": 7.24},
                {"word": "Jaylen", "start": 7.24, "end": 7.60},
                {"word": "Brown", "start": 7.72, "end": 8.31},
            ]
            turns = worker.segmented_turns(words, [events[0][0]], [])
            self.assertEqual(len(turns), 2)
            self.assertAlmostEqual(turns[0][1], mid)
            self.assertEqual(turns[1], [7.24, 8.31])

    def test_short_breath_and_silence_at_the_edges(self):
        for labels in [
            [0] * 100 + [1] * 100 + [0] * 95,
            [1] * 100 + [0] * 20 + [1] * 100,
        ]:
            self.assertEqual(list(worker.boundaries(labels, 0.0)), [])

    def test_long_exchange_without_a_breath(self):
        words = [
            {"word": w, "start": i / 2, "end": (i + 1) / 2}
            for i, w in enumerate("That's a foul on P.J. Washington. Brunson steps up to the free throw line.".split())
        ]
        self.assertEqual(worker.sentence_cuts(words, [], []), [3.0])
        # Une coupure acoustique peu après le changement a priorité.
        self.assertEqual(worker.sentence_cuts(words, [3.1], []), [])
        self.assertEqual(worker.sentence_cuts(words, [], [(2.8, 3.2)]), [])
        # Deux empreintes homogènes même si le segmentateur n'a pas vu le relais.
        audio = [1] * (3 * worker.SR) + [2] * (4 * worker.SR)
        with patch.object(worker, "voice_regions", return_value=([], [])), patch.object(
            worker, "voice_embedder", return_value=lambda samples: [min(samples), max(samples)]
        ):
            turns = worker.voice_turns(audio, words)
        self.assertEqual([t["emb"] for t in turns], [[1, 1], [2, 2]])

    def test_short_passages_keep_the_whole_voice_sample(self):
        words = [
            {"word": w, "start": i / 2, "end": (i + 1) / 2}
            for i, w in enumerate("Five all now. The game is tied.".split())
        ]
        self.assertEqual(worker.sentence_cuts(words, [], []), [])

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
