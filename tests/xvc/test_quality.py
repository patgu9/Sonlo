import json
import math
import runpy
import struct
import tempfile
import unittest
from pathlib import Path

from test_worker_protocol import FAKE, HELLO, MODEL, ROOT, WORKER, exchange, frame


def tone(hz):
    return b"".join(struct.pack("<h", round(12000 * math.sin(math.tau * hz * i / 24000))) for i in range(24000))


def extract(pcm, rate=24000):
    meta = json.dumps({"sample_rate": rate}).encode()
    return frame(10, struct.pack("<I", len(meta)) + meta + pcm, seq=4)


class Quality(unittest.TestCase):
    def test_stationary_and_changed_spectrum(self):
        from workers.xvc.quality import speaker_consistency

        first = tone(220) * 5
        stationary = speaker_consistency(first * 2)
        self.assertTrue(0.75 <= stationary <= 1)
        self.assertEqual(stationary, speaker_consistency(first * 2))
        self.assertTrue(0 <= speaker_consistency(first + tone(880) * 5) < 0.5)
        self.assertEqual(speaker_consistency(bytes(480000)), 0)

    def features(self, script, *args, model=MODEL):
        data = HELLO + frame(2, model) + extract(tone(220) * 10)
        replies, _ = exchange(data, script, *args)
        self.assertEqual([r[0] for r in replies], [101, 101, 106])
        _, ids, payload = replies[-1]
        self.assertEqual(ids[:4], [1, 2, 0, 4])
        self.assertLessEqual(len(payload), 4 * 1024 * 1024)
        size = struct.unpack_from("<I", payload)[0]
        meta = json.loads(payload[4 : 4 + size])
        self.assertEqual(meta["feature_version"], 1)
        blob = payload[4 + size :]
        self.assertTrue(blob)
        return meta["speaker_consistency"], blob

    def test_extract_after_model_before_features(self):
        result = self.features(WORKER, "--adapter", "identity")
        self.assertTrue(0.75 <= result[0] <= 1)
        self.assertEqual(result, self.features(WORKER, "--adapter", "identity"))

    def test_fake_consistency(self):
        normal, blob = self.features(FAKE)
        self.assertEqual(normal, 0.95)
        self.assertEqual(self.features(FAKE, "--low-consistency"), (0.2, blob))

    def test_features_cap_includes_metadata(self):
        from io import BytesIO

        from workers.xvc.protocol import ProtocolError, read_frame
        from workers.xvc.worker import IdentityTestAdapter, Worker

        class Oversized(IdentityTestAdapter):
            def extract_features(self, pcm24k_bytes):
                return bytes(4 * 1024 * 1024), 0.9

        worker = Worker(Oversized())
        for message in (HELLO, frame(2, MODEL)):
            worker.dispatch(read_frame(BytesIO(message)))
        with self.assertRaisesRegex(ProtocolError, "oversize"):
            worker.dispatch(read_frame(BytesIO(extract(b"xx"))))

    def test_invalid_extract(self):
        for request in (extract(b"xx", 16000), extract(b"x"), extract(b""), frame(10, b"bad")):
            replies, _ = exchange(HELLO + frame(2, MODEL) + request, WORKER, "--adapter", "identity")
            self.assertEqual(replies[-1][0], 127)
            self.assertIn(json.loads(replies[-1][2])["code"], ("invalid_metadata", "invalid_pcm"))

    def test_bridge_serializes_precomputed_conditions(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "xvc_runtime.py").write_text(
                """
def load_model(root, version): return version, 'cpu'
def precompute_conditions(model, ref): return (model, len(ref))
def serialize_features(model, conditions): return str(conditions).encode()
""",
                encoding="utf-8",
            )
            _, blob = self.features(WORKER, model=MODEL | {"model_root": tmp})
            self.assertEqual(blob, b"('v1', 160000)")

    def test_xvcf_canonical_codec_roundtrip(self):
        import struct

        from workers.xvc.model_adapter import XVCF_MAGIC, decode_xvcf_conditions

        spk = [float(i) * 0.01 for i in range(192)]
        frames = 12
        mel = [float(i) * 0.001 for i in range(128 * frames)]
        blob = (
            struct.pack("<4sHHII", XVCF_MAGIC, 1, 0, 192, frames)
            + struct.pack("<192f", *spk)
            + struct.pack(f"<{len(mel)}f", *mel)
        )

        class FakeTensor:
            def __init__(self, vals):
                self.vals = list(vals)
                self.shape = (len(vals),)

            def reshape(self, *shape):
                self.shape = shape
                return self

        class FakeTorch:
            float32 = "f32"

            @staticmethod
            def tensor(vals, dtype=None, device=None):
                return FakeTensor(vals)

        spk_t, mel_t = decode_xvcf_conditions(FakeTorch(), blob, "cpu")
        self.assertEqual(spk_t.shape, (1, 192))
        self.assertEqual(mel_t.shape, (1, 128, frames))
        self.assertAlmostEqual(spk_t.vals[10], spk[10], places=5)
        self.assertAlmostEqual(mel_t.vals[5], mel[5], places=5)


class ProfileSecretChecks(unittest.TestCase):
    def test_profile_fields_are_sensitive(self):
        checks = runpy.run_path(str(ROOT / "scripts/check-architecture.py"))
        for field in ("profile_key", "profile_key_secret"):
            self.assertIsNotNone(checks["SENSITIVE_FIELD_NAME"].search(field))
        for field in ("profileKey", "profileKeySecret"):
            errors = []
            text = f"struct Holder: CustomDebugStringConvertible {{ let {field}: String; var debugDescription: String {{ {field} }} }}"
            checks["check_swift_redaction"]("Holder.swift", text, errors)
            self.assertEqual(len(errors), 1)
            text = f'UserDefaults.standard.set({field}, forKey: "value")'
            checks["check_swift_defaults"]("Holder.swift", text, text, errors)
            self.assertEqual(len(errors), 2)
