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

    def __len__(self):
        return self.ticks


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
        def checked(wave, sr, text):
            if not wave.valid:
                raise ValueError("audio muet")
            return wave

        modules = {"soundfile": SimpleNamespace(write=write)}
        self.normalize = Mock(side_effect=lambda audio, sr: audio)
        self.fade = Mock(side_effect=lambda audio, sr, seconds: audio)
        for p in (patch.dict(sys.modules, modules), patch.object(worker, "checked_take", checked),
                  patch.object(worker, "normalize", self.normalize),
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

    def test_emphasis_does_not_change_volume(self):
        self.lines[0]["emphasis"] = 0
        self.lines[1]["emphasis"] = 2
        a, b = Wave(155), Wave(155)
        self.w.tts.generate.return_value = [a, b]
        self.batch()
        self.assertEqual([u.args for u in self.normalize.call_args_list], [(a, 100), (b, 100)])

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

    def test_bad_audio_is_retried_only_for_its_speaker(self):
        generate = self.w.tts.generate
        self.lines[1]["text"] = "OKC à 2/3 aux tirs."
        generate.side_effect = [[Wave(120), Wave(100, False)], Wave(162)]
        result = self.w.op_synth_batch({"lines": self.lines})
        self.assertEqual(result["durations"], [1.2, 1.62])
        self.assertEqual(result["retakes"], 1)
        expected = "OKC à 2 sur 3 aux tirs."
        self.assertEqual(generate.call_args_list[0].args[0][1], expected)
        generate.assert_called_with(expected, "B", language="fr")

    def test_two_bad_takes_never_replace_a_wave(self):
        self.w.tts.generate.side_effect = [Wave(100, False), Wave(105, False)]
        with self.assertRaisesRegex(ValueError, "audio muet"):
            self.w.op_synth(self.lines[0])
        self.assertFalse(Path(self.lines[0]["out"]).exists())
        self.assertEqual(self.w.tts.generate.call_count, 2)

    def test_basketball_numbers(self):
        speak = worker.spoken_french
        self.assertEqual(speak("Brown est à 6/8 aux tirs et 2/3 de loin."), "Brown est à 6 sur 8 aux tirs et 2 sur 3 de loin.")
        self.assertEqual(speak("Il est à 1 / 2."), "Il est à 1 sur 2.")
        self.assertEqual(speak("1 pt pour lui, 32 pts pour OKC."), "1 point pour lui, 32 points pour Oklahoma City.")
        for s in ("Match du 12/12/2026, 8 tirs.", "Le 12 / 12 / 2026, 8 tirs.",
                  "Les 2/3 du match.", "2/3 du terrain avant le tir.", "Victoire 122-120.", "Tirs à 5/0."):
            self.assertEqual(speak(s), s)

    def test_short_slot_and_batch_have_the_same_text(self):
        speak = worker.spoken_french
        self.assertEqual(speak("Il reste 2,4 secondes.", 1.28), "2,4 secondes !")
        for line in ["Il reste 2,4 secondes avant la pause.", "Il reste 2 secondes ?", "Il reste 2 points."]:
            self.assertEqual(speak(line, 1.28), line)
        self.assertEqual(speak("Il reste 2,4 secondes.", 2.5), "Il reste 2,4 secondes.")
        self.assertEqual(speak("OKC mène 101 à 99.", 1.7), "OKC mène 101 à 99.")
        self.lines[0].update(text="Il reste 2,4 secondes.", slot=1.28)
        self.w.tts.generate.side_effect = [[Wave(188), Wave(100)], Wave(151)]
        self.assertEqual(self.batch(), [1.51, 1])
        first, retry = self.w.tts.generate.call_args_list
        self.assertEqual(first.args[0][0], "2,4 secondes !")
        self.assertEqual(retry.args[0], first.args[0][0])

    def test_unpunctuated_fragments_keep_their_final_word(self):
        for text in ["Elle fait la passe, mais le", "Pour la première fois elle revient",
                     "Le coach leur a montré où", "Il y a faute sur"]:
            self.assertEqual(worker.french_prompt(text), text + ".")
            self.assertEqual(worker.french_prompt(worker.french_prompt(text)), text + ".")
        for text in ["Bravo", "Non !", "Fin de période.", "Et si…", "Encore un tir ?",
                     "Il attaque,", "Le score est de 86-84", "À 50 %", "Ce soir :",
                     "« Et voilà ! »", "À lui de jouer...", ""]:
            self.assertEqual(worker.french_prompt(text), text)
        self.assertEqual(worker.french_prompt("Dončić trouve Jokić"), "Dontchitch trouve Yokitch.")
        self.assertEqual(worker.french_prompt("Il reste 1 seconde", 1.0), "1 seconde !")

    def test_fragment_has_same_ending_in_batch_and_on_retry(self):
        self.lines[0]["text"] = "La possession revient à"
        self.w.tts.generate.side_effect = [[Wave(210), Wave(180)], Wave(185)]
        self.assertEqual(self.batch(), [1.85, 1.8])
        first, retry = self.w.tts.generate.call_args_list
        self.assertEqual(first.args[0], ["La possession revient à.", "Et le rebond !"])
        self.assertEqual(retry.args[0], first.args[0][0])
        self.assertEqual(self.lines[0]["text"], "La possession revient à")

    def test_single_fragment_is_french_only(self):
        self.w.tts.generate.return_value = Wave(120)
        self.w.op_synth({**self.lines[0], "text": "Il repart en défense"})
        self.w.tts.generate.assert_called_with("Il repart en défense.", "A", language="fr")
        self.w.op_synth({**self.lines[0], "text": "He goes back", "language": "en"})
        self.w.tts.generate.assert_called_with("He goes back", "A", language="en")

    def test_short_utterance_also_accounts_for_silence(self):
        self.lines[0].update(text="Temps mort !", slot=0.75)
        self.w.tts.generate.side_effect = [[Wave(117), Wave(175)], Wave(96)]
        self.assertEqual(self.batch(), [0.96, 1.75])

    def test_only_the_spoken_text_gets_pronunciation_hints(self):
        speak = worker.spoken_french
        for names in ["Jokic et Doncic", "Jokić et Dončić", "JOKIĆ et DONCIC"]:
            self.assertEqual(speak(names), "Yokitch et Dontchitch")
        self.assertEqual(speak("Tatum répond à Murray. Wembanyama contre le tir !"),
                         "Téteum répond à Meurry. Ouèmbanyama contre le tir !")
        self.assertEqual(speak("Boston CELTICS"), "Boston Sèltiks")
        self.assertEqual(speak("Stephen Curry face à Shai."), "Stèfeun Curry face à Chèye.")
        self.assertEqual(speak("Stephen Jackson et Seth Curry"), "Stephen Jackson et Seth Curry")
        self.assertEqual(speak("Tatumson et Murrayville"), "Tatumson et Murrayville")
        self.assertEqual(speak("Fin du premier quart-temps."), "Fin du premier quart.")
        self.assertEqual(speak("Début du quatrième quart‑temps."), "Début du quatrième quart.")
        for source in ["Un quart-temps très serré.", "Jokicson", "Doncicville", "Les trois quarts du terrain."]:
            self.assertEqual(speak(source), source)
        sentence = "Dončić à 3/4 de loin dans le dernier quart-temps."
        self.assertEqual(speak(speak(sentence)), speak(sentence))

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

    def test_bad_codec_frames_do_not_identify_a_voice(self):
        np = self.np
        valid = np.arange(8 * 136, dtype=np.int64).reshape(8, 136) % 1024
        worker.check_codes(valid)
        flat = valid.copy()
        flat[0] = 712
        for codes in [np.zeros_like(valid), flat, valid[:, :2], valid[:7], np.tile(valid, 4),
                      valid.reshape(-1), valid - 1, valid + 1, valid.astype(float)]:
            with self.assertRaisesRegex(ValueError, "codes de voix"):
                worker.check_codes(codes)

    def test_retry_encoding_before_any_write_and_reuse_only_checked_voices(self):
        np = self.np
        w = worker.Worker.__new__(worker.Worker)
        w.sr = 24000
        w.voices, w.prints, w.cache_dir = {}, {}, ""
        w.tts, w.disk_save = Mock(), Mock()
        bad = SimpleNamespace(codes=np.zeros((8, 75), dtype=int), duration=3)
        good = SimpleNamespace(codes=np.arange(8 * 75).reshape(8, 75), duration=3, text="Here comes the shot.")
        audio = np.zeros(3 * w.sr)
        req = dict(key="a", file=__file__, start=0, end=3, text="Here comes the shot.")
        with (patch.object(worker, "cut_reference", return_value=audio),
              patch.object(worker, "denoise", return_value=audio),
              patch.object(worker, "check_reference"),
              patch.object(worker, "verify_reference") as check):
            w.tts.voice.side_effect = [bad, bad]
            with self.assertRaisesRegex(ValueError, "codes de voix"):
                w.op_voice(req)
            self.assertEqual(w.tts.voice.call_count, 2)
            check.assert_not_called()
            self.assertFalse(w.voices or w.prints)
            w.disk_save.assert_not_called()
            check.side_effect = ValueError("mauvais texte")
            w.tts.voice.side_effect = [good]
            with self.assertRaisesRegex(ValueError, "mauvais texte"):
                w.op_voice(req)
            self.assertFalse(w.voices or w.prints)
            w.disk_save.assert_not_called()
            w.tts.voice.side_effect = [bad, good]
            check.side_effect = None
            check.reset_mock()
            self.assertTrue(w.op_voice(req)["ok"])
            self.assertTrue(w.op_voice(req)["cached"])
            check.assert_called_once_with(audio, 24000, good.text, "en")
            w.disk_save.assert_called_once()
            self.assertIs(w.voices["a"], good)

    def test_reference_checks_last_words_even_when_most_of_the_text_matches(self):
        phrase = "Jokić takes the rebound, finds Murray in the corner. He knocks down the three."
        heard = "Jokits takes the rebound. Finds Murray in the corner, he knocks down the three!"
        self.assertTrue(worker.reference_matches(phrase, heard))
        for wrong in ("", "…", "This is another game.", phrase[:-7], phrase + " They take the lead."):
            self.assertFalse(worker.reference_matches(wrong, heard))
            self.assertFalse(worker.reference_matches(heard, wrong))

    def test_control_uses_only_local_audio_and_fails_closed(self):
        def encode(buf, *args, **kwargs):
            buf.write(b"RIFF")

        modules = {"soundfile": SimpleNamespace(write=encode),
                   "reverb_tts.text": SimpleNamespace(prepare_text=lambda s, lang: s.replace("28", "twenty-eight"))}
        req = (self.np.ones(100), 24000, "He has twenty-eight points.", "en")
        with (patch.dict(sys.modules, modules),
              patch.object(worker.subprocess, "run") as run):
            run.return_value.stdout = b'{"heard": "He has 28 points."}'
            worker.verify_reference(*req)
            self.assertEqual(run.call_args.kwargs["input"], b"RIFF")
            self.assertEqual(run.call_args.kwargs["env"]["CUDA_VISIBLE_DEVICES"], "")
            self.assertNotIn("points", " ".join(run.call_args.args[0]))
            for answer in (b"{}", b"abc", b'{"heard": []}', b'{"heard":"It is a foul."}'):
                run.return_value.stdout = answer
                with self.assertRaises(ValueError):
                    worker.verify_reference(*req)
            for exc in (FileNotFoundError(), worker.subprocess.TimeoutExpired("python", 90)):
                run.side_effect = exc
                with self.assertRaisesRegex(ValueError, "indisponible"):
                    worker.verify_reference(*req)

    def test_voice_cache_does_not_restore_invalid_codes_or_text(self):
        w = worker.Worker.__new__(worker.Worker)
        w.cache_dir = self.enterContext(tempfile.TemporaryDirectory())
        Path(w.disk_path("test")).touch()
        fp = {"text": "He takes the shot.", "language": "en", "check": (worker.CHECK_REVISION, 1)}
        d = dict(fp=fp, model=worker.MODEL, language="en", text=fp["text"])
        modules = {"torch": SimpleNamespace(load=lambda *args, **kwargs: d),
                   "reverb_tts.tts": SimpleNamespace(Voice=lambda *args: args),
                   "reverb_tts.text": SimpleNamespace(prepare_text=lambda s, lang: s)}

        class Codes(self.np.ndarray):
            def long(self):
                return self

        with patch.dict(sys.modules, modules):
            d["codes"] = self.np.zeros((8, 95), dtype=int).view(Codes)
            self.assertIsNone(w.disk_load("test", fp))
            d["codes"] = self.np.arange(8 * 95).reshape(8, 95).view(Codes)
            self.assertIsNotNone(w.disk_load("test", fp))
            self.assertIsNone(w.disk_load("test", {**fp, "check": None}))
            d["text"] = "Time out."
            self.assertIsNone(w.disk_load("test", fp))

    def test_rejects_silence_clicks_dc_invalid_and_runaway_audio(self):
        np = self.np
        sr = 24000
        tone = np.sin(np.arange(sr, dtype=np.float32) * 0.1)
        click = np.zeros(sr)
        click[1000] = 0.9
        for x in [np.zeros(sr), np.ones(sr), click, tone * 1e-6,
                  np.array([]), np.append(tone, np.nan), np.tile(tone, 5)]:
            with self.assertRaises(ValueError):
                worker.checked_take(x, sr, "Oui !")
        # Un score à trois chiffres prend plus de temps que sa forme écrite.
        self.assertEqual(len(worker.checked_take(np.tile(tone, 3), sr, "101-99")), 3 * sr)
        with self.assertRaisesRegex(ValueError, "incomplète"):
            worker.checked_take(tone[:6000], sr, "La balle ressort pour Tatum à trois points.")

    def test_preserves_internal_pause_and_protects_consonants(self):
        np = self.np
        sr = 24000
        tone = np.sin(np.arange(sr, dtype=np.float32) * 0.1)
        body = np.concatenate([tone, np.zeros(sr // 2), tone])
        take = worker.checked_take(np.pad(body, (sr, sr)), sr, "Rebond… et ça rentre !")
        self.assertEqual(len(take), len(body) + round(0.11 * sr))
        np.testing.assert_array_equal(take[960:960+len(body)], body)

    def test_reference_rejects_stationary_noise_and_clipping(self):
        np = self.np
        sr = 24000
        t = np.arange(sr * 3, dtype=np.float32) / sr
        carrier = np.sin(2 * np.pi * 220 * t)
        speech = carrier * (0.25 + 0.24 * np.cos(2 * np.pi * 4 * t))
        worker.check_reference(speech, sr)
        noise = np.random.default_rng(42).standard_normal(len(t)) * 0.04
        for bad in [noise, carrier * 0.05, np.clip(speech * 6, -1, 1),
                    np.pad(speech[:sr], sr), speech / 1000]:
            with self.assertRaises(ValueError):
                worker.check_reference(bad, sr)
        # Des variations de niveau ne suffisent pas à reconnaître une voix.
        # Le filtre peut donner au bruit une hauteur artificielle.
        claps = noise * (1.2 + np.sin(2 * np.pi * 5 * t))
        with self.assertRaisesRegex(ValueError, "couverte"):
            worker.check_reference(speech, sr, claps)
        # Un filtre peut aussi moduler un sifflet ou un son continu.
        with self.assertRaisesRegex(ValueError, "bruit continu"):
            worker.check_reference(speech, sr, carrier * 0.05)
        with self.assertRaisesRegex(ValueError, "bruit continu"):
            worker.check_reference(carrier * 0.05, sr, speech)
        with self.assertRaisesRegex(ValueError, "saturée"):
            worker.check_reference(speech, sr, np.clip(speech * 6, -1, 1))
        worker.check_reference(speech, sr, speech + noise)

    def test_perceived_volume_at_different_frequencies_and_rates(self):
        np = self.np
        for sr in (16000, 24000, 48000):
            t = np.arange(sr * 2) / sr
            # À 1 kHz et avec une amplitude de 0,1, une sinusoïde mono
            # mesure environ -23 LUFS avec le filtre ebur128 de FFmpeg.
            tone = 0.1 * np.sin(2 * np.pi * t * 1000)
            self.assertAlmostEqual(worker.integrated(worker.loudness_blocks(tone, sr)), -23.0, delta=0.15)
            for frequency, peak in ((110, 0.03), (360, 0.7), (3100, 0.35)):
                x = (peak * np.sin(2 * np.pi * t * frequency)).astype(np.float32)
                y = worker.normalize(x, sr)
                self.assertEqual(len(y), len(x))
                self.assertEqual(y.dtype, np.float32)
                self.assertAlmostEqual(worker.integrated(worker.loudness_blocks(y, sr)), -19.5, delta=0.06)
                self.assertLessEqual(np.max(np.abs(y)), worker.PEAK_MAX + 1e-6)

    def test_short_call_is_not_boosted_and_silence_stays_silent(self):
        np = self.np
        sr = 24000
        x = np.sin(2 * np.pi * np.arange(sr) * 400 / sr).astype(np.float32)
        y = worker.normalize(x[:sr // 6], sr)
        ref = worker.normalize(x, sr)
        self.assertAlmostEqual(float(np.max(y)), float(np.max(ref)), delta=0.001)
        for z in [np.array([], dtype=np.float32), np.zeros(sr, dtype=np.float32), x * 1e-6]:
            np.testing.assert_array_equal(worker.normalize(z, sr), z)

    def test_limit_one_peak_locally_and_keep_speech_level(self):
        np = self.np
        sr = 24000
        x = np.sin(np.arange(2 * sr) * 0.1).astype(np.float32) * 0.16
        for pos in (0, 24, 5101, sr, len(x) - 1):
            z = x.copy()
            z[pos] = 3.0
            y = worker.tame_peaks(z, sr)
            self.assertEqual(len(y), len(z))
            self.assertLessEqual(np.max(np.abs(y)), worker.PEAK_MAX + 1e-6)
            self.assertAlmostEqual(y[pos], worker.PEAK_MAX, places=5)
            np.testing.assert_allclose(y[np.abs(np.arange(len(z)) - pos) > sr // 4],
                                       x[np.abs(np.arange(len(z)) - pos) > sr // 4], atol=1e-6)
            self.assertAlmostEqual(worker.integrated(worker.loudness_blocks(worker.normalize(z, sr), sr)),
                                   -19.5, delta=0.10)

    def test_reduce_internal_swings_without_amplifying_pauses(self):
        np = self.np
        sr = 24000
        tone = np.sin(np.arange(sr * 2) * 0.1).astype(np.float32)
        x = np.concatenate([tone * 0.07, np.zeros(sr), tone * 0.35])
        y = worker.normalize(x, sr)
        self.assertFalse(y[sr * 2:sr * 3].any())
        self.assertAlmostEqual(worker.integrated(worker.loudness_blocks(y, sr)), -19.5, delta=0.08)
        # Atténuer un écart d'environ 14 dB, sans effacer le relief.
        delta = 20 * np.log10(np.std(y[-sr:]) / np.std(y[:sr]))
        self.assertGreater(delta, 1)
        self.assertLess(delta, 9)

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
