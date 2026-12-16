import hashlib
import importlib.util
import io
import os
import struct
import sys
from pathlib import Path
from typing import Protocol

from .dsp import Resampler, unpack_pcm

XVCF_MAGIC = b"XVCF"
XVCF_VERSION = 1
XVCF_SPEAKER_DIM = 192
XVCF_MEL_BINS = 128


def encode_xvcf_conditions(torch, conditions) -> bytes:
    speaker, frame = conditions
    spk = speaker.detach().to(device="cpu", dtype=torch.float32).contiguous().reshape(-1)
    mel = frame.detach().to(device="cpu", dtype=torch.float32).contiguous()
    if mel.ndim == 3 and mel.shape[0] == 1:
        mel = mel.squeeze(0)
    if spk.numel() != XVCF_SPEAKER_DIM or mel.ndim != 2 or mel.shape[0] != XVCF_MEL_BINS or mel.shape[1] < 1:
        raise ValueError("invalid_features")
    header = struct.pack("<4sHHII", XVCF_MAGIC, XVCF_VERSION, 0, XVCF_SPEAKER_DIM, int(mel.shape[1]))
    return header + spk.numpy().astype("<f4", copy=False).tobytes() + mel.numpy().astype("<f4", copy=False).tobytes()


def decode_xvcf_conditions(torch, data: bytes, device):
    if len(data) < 16 or data[:4] != XVCF_MAGIC:
        raise ValueError("invalid_features")
    _, version, _, spk_dim, mel_frames = struct.unpack("<4sHHII", data[:16])
    expected = 16 + (spk_dim + XVCF_MEL_BINS * mel_frames) * 4
    if version != XVCF_VERSION or spk_dim != XVCF_SPEAKER_DIM or mel_frames < 1 or len(data) != expected:
        raise ValueError("invalid_features")
    spk_end = 16 + spk_dim * 4
    spk_vals = struct.unpack(f"<{spk_dim}f", data[16:spk_end])
    mel_vals = struct.unpack(f"<{XVCF_MEL_BINS * mel_frames}f", data[spk_end:])
    spk = torch.tensor(spk_vals, dtype=torch.float32, device=device).reshape(1, spk_dim)
    mel = torch.tensor(mel_vals, dtype=torch.float32, device=device).reshape(1, XVCF_MEL_BINS, mel_frames)
    return spk, mel


class ModelAdapter(Protocol):
    def load(self, root: str, version: str) -> str: ...
    def extract_features(self, pcm24k_bytes: bytes) -> tuple[bytes, float]: ...
    def prepare_features(self, source: str, data: bytes) -> None: ...
    def begin_turn(self) -> object: ...
    def step(self, context: object, window: list[float]) -> list[float]: ...
    def drain(self, context: object) -> list[float]: ...
    def cancel_turn(self, context: object) -> None: ...


class WindowAdapter:
    """Each forward pass gets the full history. Only StreamState retains audio."""

    def begin_turn(self):
        return None

    def drain(self, context):
        return []

    def cancel_turn(self, context):
        pass


class IdentityTestAdapter(WindowAdapter):
    def load(self, root, version):
        return "cpu"

    def prepare_features(self, source, data):
        pass

    def extract_features(self, pcm24k_bytes: bytes) -> tuple[bytes, float]:
        from .quality import speaker_consistency

        return hashlib.sha256(pcm24k_bytes).digest(), speaker_consistency(pcm24k_bytes)

    def step(self, context, window):
        return window


class XvcRuntimeAdapter(WindowAdapter):
    """Load a verified xvc_runtime.py bridge or bins/infer_utils.py with configs/xvc.yaml and ckpts/xvc.pt."""

    def load(self, root, version):
        root = Path(root).resolve(strict=True)
        os.environ["HF_HUB_OFFLINE"] = "1"
        bridge = root / "xvc_runtime.py"
        self.native = not bridge.is_file()
        path = root / "bins/infer_utils.py" if self.native else bridge
        spec = importlib.util.spec_from_file_location("xvc_runtime", path)
        self.runtime = importlib.util.module_from_spec(spec)
        sys.path.insert(0, str(root))
        sys.modules[spec.name] = self.runtime
        spec.loader.exec_module(self.runtime)
        if self.native:
            import torch

            self.torch = torch
            cfg, self.model, self.device = self.runtime.load_xvc(
                str(root / "configs/xvc.yaml"), str(root / "ckpts/xvc.pt"), 0, False
            )
            if cfg["sample_rate"] != 16000:
                raise ValueError("unsupported model rate")
            if torch.backends.mps.is_available():
                self.device = torch.device("mps")
                self.model.to(self.device)
        else:
            self.model, self.device = self.runtime.load_model(str(root), version)
        return str(self.device)

    def tensor(self, data):
        return self.torch.tensor(data, dtype=self.torch.float32, device=self.device).reshape(1, 1, -1)

    def prepare_features(self, source, data):
        if source == "features":
            if self.native:
                if data[:4] == XVCF_MAGIC:
                    self.conditions = decode_xvcf_conditions(self.torch, data, self.device)
                else:
                    self.conditions = self.torch.load(io.BytesIO(data), map_location=self.device, weights_only=True)
            else:
                self.conditions = self.runtime.load_features(self.model, data)
            return
        self.conditions = self._precompute(data)

    def _precompute(self, data):
        ref = Resampler(24000, 16000).process(unpack_pcm(data), last=True)
        if self.native:
            ref.extend([0.0] * (-len(ref) % 1280))
            target = self.tensor(ref)
            return self.runtime.precompute_conditions(self.model, target, target)
        return self.runtime.precompute_conditions(self.model, ref)

    def extract_features(self, pcm24k_bytes: bytes) -> tuple[bytes, float]:
        from .quality import speaker_consistency

        conditions = self._precompute(pcm24k_bytes)
        if self.native:
            blob = encode_xvcf_conditions(self.torch, conditions)
        else:
            blob = self.runtime.serialize_features(self.model, conditions)
        return blob, speaker_consistency(pcm24k_bytes)

    def step(self, context, window):
        result = self.runtime.run_stream_chunk_forward(
            self.model, self.tensor(window) if self.native else window, *self.conditions
        )
        if self.native:
            return result.detach().flatten().cpu().tolist()
        return result
