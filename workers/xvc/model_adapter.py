import hashlib
import importlib.util
import io
import os
import sys
from pathlib import Path
from typing import Protocol

from .dsp import Resampler, unpack_pcm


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
            buffer = io.BytesIO()
            self.torch.save(conditions, buffer)
            blob = buffer.getvalue()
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
