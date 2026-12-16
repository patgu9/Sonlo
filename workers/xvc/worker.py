import argparse
import json
import sys
from pathlib import Path

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
    __package__ = "xvc"

from .protocol import Frame, ProtocolError, isolate_binary_stdout, read_frame, validate, write_frame
from .protocol import FrameKind as K

if __name__ == "__main__":
    output = isolate_binary_stdout()

import contextlib

from .dsp import SampleCountMismatchError, StreamState
from .model_adapter import IdentityTestAdapter, ModelAdapter, XvcRuntimeAdapter


def config(payload):
    try:
        data = json.loads(payload.decode("utf-8"))
    except ValueError as e:
        raise ProtocolError("invalid_json") from e
    if not isinstance(data, dict):
        raise ProtocolError("invalid_config")
    return data


def split_metadata(payload):
    size = int.from_bytes(payload[:4], "little")
    if not 0 < size <= 4096 or len(payload) <= size + 4:
        raise ProtocolError("invalid_metadata")
    meta = config(payload[4 : 4 + size])
    return meta, payload[4 + size :]


def parse_features(payload):
    meta, data = split_metadata(payload)
    version = meta.get("profile_version")
    source = meta.get("source_kind")
    if (
        type(version) is not int
        or not 1 <= version <= 65535
        or source not in ("features", "reference_pcm24k")
        or (source == "reference_pcm24k" and len(data) % 2)
    ):
        raise ProtocolError("invalid_features")
    return version, source, data


class Worker:
    def __init__(self, adapter: ModelAdapter):
        self.adapter = adapter
        self.epochs = None
        self.step_ms = None
        self.ready = False
        self.turns: dict[int, StreamState] = {}

    def dispatch(self, f):
        epochs = (f.worker_epoch, f.session_epoch)
        k = f.kind
        if self.epochs is None:
            if k != K.HELLO or config(f.payload).get("protocol_version") != 1:
                raise ProtocolError("expected_hello")
            self.epochs = epochs
            return [f.reply(K.READY, dict(protocol_version=1, model_id="xvc", capabilities=["streaming_vc"]))]
        if epochs != self.epochs:
            raise ProtocolError("stale_epoch")
        if k == K.SHUTDOWN:
            return []
        if k == K.LOAD_MODEL and self.step_ms is None:
            cfg = config(f.payload)
            step = cfg.get("step_ms")
            root, version = cfg.get("model_root"), cfg.get("model_version")
            if (
                type(step) is not int
                or step not in (160, 200)
                or cfg.get("sample_rate") != 24000
                or not all(isinstance(v, str) and v for v in (root, version))
            ):
                raise ProtocolError("invalid_model")
            device = self.adapter.load(root, version)
            self.step_ms = step
            return [f.reply(K.READY, dict(model_version=version, step_ms=step, sample_rate=24000, device=device))]
        if k == K.EXTRACT and self.step_ms:
            meta, pcm = split_metadata(f.payload)
            if meta.get("sample_rate") != 24000 or len(pcm) % 2:
                raise ProtocolError("invalid_pcm")
            blob, score = self.adapter.extract_features(pcm)
            if not blob or not 0 <= score <= 1:
                raise ProtocolError("invalid_features")
            header = json.dumps(dict(feature_version=1, speaker_consistency=score)).encode()
            validate(K.FEATURES, 4 + len(header) + len(blob))
            return [f.reply(K.FEATURES, len(header).to_bytes(4, "little") + header + blob)]
        if k == K.LOAD_FEATURES and self.step_ms and not self.ready:
            version, source, data = parse_features(f.payload)
            self.adapter.prepare_features(source, data)
            self.ready = True
            return [f.reply(K.READY, dict(profile_version=version))]
        if not self.ready:
            raise ProtocolError("not_ready")
        turn = f.turn_gen
        if k == K.WARMUP_STEP:
            state = StreamState(self.step_ms, self.adapter)
            try:
                state.submit(f.payload[:11520].ljust(11520, b"\0"))
            finally:
                state.cancel()
            return [f.reply(K.STEP_DONE)]
        if k == K.BEGIN_TURN and turn not in self.turns:
            self.turns[turn] = StreamState(self.step_ms, self.adapter)
            return [f.reply(K.READY)]
        if k == K.CANCEL_TURN:
            state = self.turns.pop(turn, None)
            if state:
                state.cancel()
            return [f.reply(K.CANCELLED)]
        if k not in (K.STEP, K.DRAIN) or turn not in self.turns:
            raise ProtocolError("invalid_turn")
        if f.real_samples * 2 > len(f.payload):
            raise ProtocolError("invalid_samples")
        state = self.turns[turn]
        pcm = state.submit(f.payload[: f.real_samples * 2])
        if k == K.DRAIN:
            pcm += state.drain()
            del self.turns[turn]
        frames = []
        for offset in range(0, len(pcm), 65536):
            part = pcm[offset : offset + 65536]
            frames.append(f.reply(K.AUDIO, part, len(part) // 2))
        frames.append(f.reply(K.DRAINED if k == K.DRAIN else K.STEP_DONE))
        return frames


def serve(worker, output):
    while True:
        f = Frame(K.ERROR)
        try:
            f = read_frame(sys.stdin.buffer)
            if f is None:
                return
            responses = worker.dispatch(f)
        except ProtocolError as e:
            code = str(e)
        except SampleCountMismatchError:
            code = "sample_count_mismatch"
        except Exception:
            code = "model_error"
        else:
            for response in responses:
                write_frame(output, response)
            if f.kind == K.SHUTDOWN:
                return
            continue
        write_frame(output, f.reply(K.ERROR, dict(code=code, fatal=True)))
        return


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--adapter", choices=["xvc", "identity"], default="xvc")
    args = parser.parse_args()
    with contextlib.suppress(BrokenPipeError):
        serve(Worker(IdentityTestAdapter() if args.adapter == "identity" else XvcRuntimeAdapter()), output)
