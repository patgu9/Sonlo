import hashlib
import io
import json
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WORKER = ROOT / "workers/xvc/worker.py"
FAKE = ROOT / "tests/fixtures/personal-voice/fake_worker.py"
HEADER = struct.Struct("<4sHHIQQQQII")
MODEL = dict(model_root=".", model_version="v1", step_ms=160, sample_rate=24000)


def frame(kind, payload=b"", turn=0, session=2, worker=1, seq=0):
    if isinstance(payload, dict):
        payload = json.dumps(payload).encode()
    n = len(payload) // 2 if kind in (4, 6, 7) else 0
    return HEADER.pack(b"SXVC", 1, kind, len(payload), worker, session, turn, seq, n, int(n == 5760)) + payload


def features(**meta):
    data = json.dumps(meta).encode()
    return frame(3, struct.pack("<I", len(data)) + data + b"\x01\x00" * 512)


HELLO = frame(1, {"protocol_version": 1})
PROFILE = features(profile_version=1, source_kind="reference_pcm24k")
SETUP = HELLO + frame(2, MODEL) + PROFILE


def exchange(data, script=WORKER, *args):
    proc = subprocess.run([sys.executable, str(script), *args], input=data, capture_output=True, timeout=8, check=True)
    stream = io.BytesIO(proc.stdout)
    replies = []
    while header := stream.read(52):
        magic, v, k, size, *ids = HEADER.unpack(header)
        payload = stream.read(size)
        if (magic, v, len(payload)) != (b"SXVC", 1, size):
            raise ValueError("invalid response")
        replies.append((k, ids, payload))
    return replies, proc.stderr


class Protocol(unittest.TestCase):
    def test_header_and_caps(self):
        from workers.xvc.protocol import ProtocolError, read_frame

        for k in [*range(1, 11), *range(101, 107), 127]:
            cap = {3: 4194304, 106: 4194304, 10: 16777216, **dict.fromkeys([4, 6, 7, 102, 104], 65536)}.get(k, 4096)
            header = HEADER.pack(b"SXVC", 1, k, cap, 1, 2, 3, 4, 5, 1)
            self.assertEqual(len(read_frame(io.BytesIO(header + bytes(cap))).payload), cap)
            stream = io.BytesIO(header[:8] + struct.pack("<I", cap + 2) + header[12:] + b"x")
            with self.assertRaises(ProtocolError):
                read_frame(stream)
            self.assertEqual(stream.tell(), 52)
        for bad in [
            b"junk" + HELLO[4:],
            HELLO[:4] + b"\x02\0" + HELLO[6:],
            frame(99),
            HELLO[:-1],
            *[frame(k, b"x") for k in [4, 6, 7, 102, 104]],
        ]:
            with self.assertRaises(ProtocolError):
                read_frame(io.BytesIO(bad))

    def test_config_order_and_epochs(self):
        for data in [
            HELLO + frame(2, {k: v for k, v in MODEL.items() if k != "step_ms"}),
            HELLO + frame(2, MODEL | {"step_ms": 120}),
            HELLO + frame(2, MODEL | {"sample_rate": 16000}),
            HELLO + frame(2, MODEL) + features(source_kind="features"),
            HELLO + frame(2, MODEL) + features(profile_version=0, source_kind="features"),
            HELLO + frame(4),
            HELLO + frame(5),
            SETUP + frame(5, session=3),
            SETUP + frame(5, worker=3),
            SETUP + frame(6),
        ]:
            replies, err = exchange(data, WORKER, "--adapter", "identity")
            self.assertEqual(replies[-1][0], 127)
            self.assertEqual(set(json.loads(replies[-1][2])), {"code", "fatal"})
            self.assertNotIn(b"Traceback", err)

    def test_cancel_and_warmup(self):
        data = (
            SETUP
            + frame(4)
            + frame(5, turn=7)
            + frame(5, turn=8)
            + frame(8, turn=7)
            + frame(6, bytes(11520), 8, seq=9)
            + frame(7, bytes(200), 8)
            + frame(9)
        )
        replies, _ = exchange(data, WORKER, "--adapter", "identity")
        self.assertEqual([k for k, _, _ in replies[:7]], [101, 101, 101, 103, 101, 101, 105])
        self.assertEqual(json.loads(replies[2][2]), {"profile_version": 1})
        audio = [(ids, p) for k, ids, p in replies if k == 102]
        self.assertEqual(audio[0][0][:4], [1, 2, 8, 9])
        self.assertTrue(all(ids[2] == 8 and ids[4] * 2 == len(p) for ids, p in audio))
        self.assertEqual(sum(len(p) for _, p in audio), 5860 * 2)
        self.assertEqual(replies[-1][0], 104)

    def test_fake_worker_stdout_and_environment(self):
        replies, err = exchange(HELLO, FAKE, "--stray-print", "--env-audit", "--stderr-flood")
        self.assertEqual(replies[0][0], 101)
        self.assertIn("env_keys", json.loads(replies[0][2]))
        self.assertIn(b"stray", err)
        self.assertGreater(len(err), 65536)

    def test_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ["python", "worker.py", "weights"]:
                (root / name).write_bytes(b"abc")
            subprocess.run(
                [
                    sys.executable,
                    str(WORKER.with_name("build_manifest.py")),
                    tmp,
                    "--interpreter",
                    "python",
                    "--entrypoint",
                    "worker.py",
                    "--model-version",
                    "v1",
                ],
                check=True,
                timeout=5,
            )
            manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest["schema_version"], 1)
            self.assertEqual(manifest["protocol_version"], 1)
            self.assertEqual(
                manifest["files"],
                [
                    dict(path=p, size=3, sha256=hashlib.sha256(b"abc").hexdigest())
                    for p in ["python", "weights", "worker.py"]
                ],
            )

    def test_local_runtime(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "xvc_runtime.py").write_text(
                """
def load_model(root,version):
    return version,'cpu'
def precompute_conditions(model,reference):
    assert len(reference)>0
    return (0.125,)
def run_stream_chunk_forward(model,window,value):
    assert len(window)==10240
    return [value]*len(window)
""",
                encoding="utf-8",
            )
            replies, _ = exchange(
                HELLO + frame(2, MODEL | {"model_root": tmp}) + PROFILE + frame(5) + frame(7, bytes(8640))
            )
            self.assertEqual(replies[-1][0], 104)
            self.assertTrue(any(any(p) for k, _, p in replies if k == 102))


class Streaming(unittest.TestCase):
    def test_counts_and_continuity(self):
        from workers.xvc.dsp import StreamState
        from workers.xvc.model_adapter import IdentityTestAdapter

        for tier in (160, 200):

            def convert(parts, tier=tier):
                state = StreamState(tier, IdentityTestAdapter())
                pcm = b"".join(state.submit(part) for part in parts) + state.drain()
                self.assertEqual(state.input_samples, state.emitted_samples)
                return pcm

            for n in (0, 1, 3839, 3840, 4320, 4800, 5759, 5760, 31001):
                data = b"\xff\x1f" * n
                result = convert([data])
                self.assertEqual(len(result), 2 * n)
                self.assertEqual(result, convert([data[:2330], data[2330:]]))
                self.assertEqual(convert([bytes(n * 2)]), bytes(n * 2))
                if n > 3800:
                    self.assertTrue(any(result))
                    self.assertLess(max(map(abs, struct.unpack("<100h", result[-200:]))), 500)

    def test_short_model_output(self):
        from workers.xvc.dsp import SampleCountMismatchError, StreamState
        from workers.xvc.model_adapter import IdentityTestAdapter

        class Broken(IdentityTestAdapter):
            def step(self, *args):
                return []

        state = StreamState(160, Broken())
        state.submit(bytes(8640))
        with self.assertRaises(SampleCountMismatchError):
            state.drain()

    def test_replay(self):
        traces = json.loads(FAKE.with_name("bursts.json").read_text(encoding="utf-8"))
        self.assertEqual(len(traces), 9)
        for trace in traces:
            for turn in trace["turns"]:
                self.assertEqual(sum(p["samples"] for p in turn["packets"]), turn["input_samples"])
                self.assertLessEqual(max(p["samples"] for p in turn["packets"]), 13440)


class GuardCoverage(unittest.TestCase):
    def test_worker_portability(self):
        import runpy

        check = runpy.run_path(str(ROOT / "scripts/check-architecture.py"))["check_portability"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in (".gitattributes", "rustfmt.toml"):
                (root / name).write_bytes((ROOT / name).read_bytes())
            file = root / "workers/xvc/bad.py"
            file.parent.mkdir(parents=True)
            file.write_text('open("a", "r")', encoding="utf-8")
            errors = []
            check(root, errors)
            self.assertTrue(any("workers/xvc/bad.py" in e for e in errors), errors)
