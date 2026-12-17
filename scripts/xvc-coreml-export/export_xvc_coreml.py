#!/usr/bin/env python3
"""Offline Core ML 2-stage hybrid X-VC converter, manifest builder, and packager.

Supports two modes:
1. `--from-checkpoints`: Converts upstream `xvc.pt` + `xvc.yaml` (with `Jerrister/X-VC`
   repo checkout) into the 3 compiled Core ML `.mlmodelc` bundles:
     - `xvc_acoustic_fp32.mlmodelc` (Stage 1 FP32: acoustic_encoder + CleanAcousticQuantizer)
     - `xvc_main_fp16.mlmodelc` (Stage 2 FP16: CleanWhisperMelConv + WhisperVQ + converter + decoder)
     - `xvc_eres2net_fp16.mlmodelc` (ERes2Net FP16 speaker enrollment encoder)
2. `--from-compiled-dir`: Assembles existing compiled `.mlmodelc` bundles into a schema v2
   Core ML runtime directory (`manifest.json` + zero symlinks).

Optionally writes a deterministic `.tar.gz` release archive natively extractable by macOS
`/usr/bin/tar` (libarchive + zlib, zero external `zstd` dependency) with pinned SHA-256.
"""

from __future__ import annotations

import argparse
import ctypes
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
from contextlib import suppress
from pathlib import Path
from typing import Any

REQUIRED_MODELS: dict[str, str] = {
    "acoustic": "xvc_acoustic_fp32.mlmodelc",
    "main": "xvc_main_fp16.mlmodelc",
    "speaker": "xvc_eres2net_fp16.mlmodelc",
}


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while chunk := handle.read(65_536):
            digest.update(chunk)
    return digest.hexdigest()


def _existing_ancestors_inodes(path: Path) -> set[tuple[int, int]]:
    inodes: set[tuple[int, int]] = set()
    cur = path
    while True:
        try:
            st = cur.stat()
            inodes.add((st.st_dev, st.st_ino))
        except OSError:
            pass
        parent = cur.parent
        if parent == cur:
            break
        cur = parent
    return inodes


def _canonical_ancestor_and_tail(path: Path) -> tuple[tuple[int, int], tuple[str, ...]]:
    cur = path.resolve()
    tail: list[str] = []
    while not cur.exists():
        parent = cur.parent
        if parent == cur:
            break
        part = cur.name.casefold() if sys.platform == "darwin" else cur.name
        tail.append(part)
        cur = parent
    st = cur.stat()
    return (st.st_dev, st.st_ino), tuple(reversed(tail))


def validate_no_overlap(source: Path, destination: Path) -> None:
    """Reject equal or ancestor/descendant paths, including case-insensitive APFS aliases."""
    src_resolved = source.resolve()
    dst_resolved = destination.resolve()
    if (
        src_resolved == dst_resolved
        or src_resolved.is_relative_to(dst_resolved)
        or dst_resolved.is_relative_to(src_resolved)
    ):
        raise ValueError(f"Output path ({dst_resolved}) must not overlap input path ({src_resolved}).")

    src_anc_inode, src_tail = _canonical_ancestor_and_tail(source)
    dst_anc_inode, dst_tail = _canonical_ancestor_and_tail(destination)

    # Check filesystem identity across existing paths and all existing ancestors (handles APFS case-insensitivity).
    if not src_tail and src_anc_inode in _existing_ancestors_inodes(dst_resolved):
        raise ValueError(f"Output path ({dst_resolved}) must not overlap input path ({src_resolved}).")
    if not dst_tail and dst_anc_inode in _existing_ancestors_inodes(src_resolved):
        raise ValueError(f"Output path ({dst_resolved}) must not overlap input path ({src_resolved}).")

    # Check shared nearest-existing-ancestor with overlapping (casefolded on macOS) non-existent tail.
    if src_anc_inode == dst_anc_inode:
        shorter = min(len(src_tail), len(dst_tail))
        if src_tail[:shorter] == dst_tail[:shorter]:
            raise ValueError(f"Output path ({dst_resolved}) must not overlap input path ({src_resolved}).")


def validate_outputs_disjoint(
    protected_inputs: list[Path],
    output_dir: Path,
    archive_path: Path | None,
) -> None:
    out = output_dir.resolve()
    for inp in protected_inputs:
        validate_no_overlap(inp, out)
    if archive_path is not None:
        arc = archive_path.resolve()
        if arc.exists() and arc.is_dir():
            raise ValueError(f"Archive path must be a file, not a directory: {arc}")
        validate_no_overlap(out, arc)
        for inp in protected_inputs:
            validate_no_overlap(inp, arc)


def atomic_replace_dir(staging_dir: Path, output_dir: Path) -> None:
    """Replace output_dir with staging_dir without an absence window on macOS APFS/HFS+."""
    if not output_dir.exists():
        staging_dir.rename(output_dir)
        return
    if sys.platform == "darwin":
        libc = ctypes.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True)
        # RENAME_SWAP = 0x00000002 on macOS — fail fast instead of falling back to an absence window.
        res = libc.renamex_np(
            os.fsencode(staging_dir),
            os.fsencode(output_dir),
            ctypes.c_uint(0x00000002),
        )
        if res != 0:
            err = ctypes.get_errno()
            raise OSError(err, os.strerror(err), str(staging_dir), None, str(output_dir))
        shutil.rmtree(staging_dir, ignore_errors=True)
        return
    backup_dir = Path(tempfile.mkdtemp(prefix=".xvc-export-old-", dir=output_dir.parent))
    backup_dir.rmdir()
    output_dir.rename(backup_dir)
    try:
        staging_dir.rename(output_dir)
    except Exception:
        if backup_dir.exists() and not output_dir.exists():
            backup_dir.rename(output_dir)
        raise
    shutil.rmtree(backup_dir, ignore_errors=True)


def validate_regular_tree(src: Path) -> None:
    if src.is_symlink() or not src.is_dir():
        raise ValueError(f"Expected non-symlink directory: {src}")
    for child in sorted(src.iterdir()):
        if child.is_symlink():
            raise ValueError(f"Symlink forbidden in Core ML bundle: {child}")
        if child.is_dir():
            validate_regular_tree(child)
        elif not child.is_file():
            raise ValueError(f"Special file forbidden in Core ML bundle: {child}")


def copy_regular_tree(src: Path, dst: Path) -> None:
    validate_regular_tree(src)
    dst.mkdir(parents=True, exist_ok=True)
    for child in sorted(src.iterdir()):
        target = dst / child.name
        if child.is_dir():
            copy_regular_tree(child, target)
        else:
            shutil.copyfile(child, target)


def build_coreml_v2_manifest(runtime_dir: Path, model_version: str = "v1") -> dict[str, Any]:
    files: list[dict[str, object]] = []
    for rel_bundle in REQUIRED_MODELS.values():
        bundle_dir = runtime_dir / rel_bundle
        if bundle_dir.is_symlink() or not bundle_dir.is_dir():
            raise FileNotFoundError(f"Missing required Core ML bundle: {bundle_dir}")
        for item in sorted(bundle_dir.rglob("*")):
            if item.is_symlink():
                raise ValueError(f"Symlink forbidden: {item}")
            if item.is_file():
                rel = item.relative_to(runtime_dir).as_posix()
                files.append(
                    {
                        "path": rel,
                        "size": item.stat().st_size,
                        "sha256": sha256_file(item),
                    }
                )
    if not files:
        raise ValueError("No files found inside Core ML model bundles.")
    return {
        "schema_version": 2,
        "protocol_version": 1,
        "runtime_kind": "coreml",
        "model_id": "xvc",
        "model_version": model_version,
        "feature_version": 1,
        "models": dict(REQUIRED_MODELS),
        "files": files,
    }


def _normalize_tarinfo(info: tarfile.TarInfo) -> tarfile.TarInfo:
    info.uid = 0
    info.gid = 0
    info.uname = ""
    info.gname = ""
    info.mtime = 0
    info.mode = 0o755 if info.isdir() else 0o644
    return info


def package_archive(runtime_dir: Path, archive_path: Path) -> str:
    """Write a deterministic `.tar.gz` archive via sibling staging + atomic os.replace."""
    resolved = archive_path.resolve()
    validate_no_overlap(runtime_dir, resolved)
    resolved.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=".xvc-archive-", dir=resolved.parent)
    os.close(fd)
    tmp_path = Path(tmp_name)
    try:
        if resolved.suffix == ".zst":
            if not shutil.which("zstd"):
                raise RuntimeError("zstd executable not found; prefer .tar.gz for native macOS extraction.")
            raw_tar = tmp_path.with_suffix(".tar")
            try:
                with tarfile.open(raw_tar, "w", format=tarfile.PAX_FORMAT) as tar:
                    for item in sorted(runtime_dir.rglob("*")):
                        if item.is_file():
                            tar.add(
                                item,
                                arcname=item.relative_to(runtime_dir).as_posix(),
                                recursive=False,
                                filter=_normalize_tarinfo,
                            )
                subprocess.run(
                    ["zstd", "-3", "-f", "-o", str(tmp_path), str(raw_tar)],
                    check=True,
                    encoding="utf-8",
                )
            finally:
                raw_tar.unlink(missing_ok=True)
        else:
            with (
                tmp_path.open("wb") as raw_out,
                gzip.GzipFile(filename="", mode="wb", fileobj=raw_out, compresslevel=6, mtime=0) as gz,
                tarfile.open(fileobj=gz, mode="w", format=tarfile.PAX_FORMAT) as tar,
            ):
                for item in sorted(runtime_dir.rglob("*")):
                    if item.is_file():
                        tar.add(
                            item,
                            arcname=item.relative_to(runtime_dir).as_posix(),
                            recursive=False,
                            filter=_normalize_tarinfo,
                        )
        digest = sha256_file(tmp_path)
        os.replace(tmp_path, resolved)
        return digest
    except Exception:
        tmp_path.unlink(missing_ok=True)
        raise


def _locate_compiled_bundles(compiled_dir: Path) -> dict[str, Path]:
    resolved: dict[str, Path] = {}
    for key, expected_name in REQUIRED_MODELS.items():
        candidate = compiled_dir / expected_name
        if not candidate.is_dir() and key == "speaker":
            alt = compiled_dir / "eres2net_fp16.mlmodelc"
            if alt.is_dir():
                candidate = alt
        if not candidate.is_dir() or candidate.is_symlink():
            raise FileNotFoundError(f"Could not locate non-symlink {expected_name} in {compiled_dir}")
        validate_regular_tree(candidate)
        resolved[expected_name] = candidate
    return resolved


def assemble_from_compiled(
    compiled_dir: Path,
    output_dir: Path,
    archive_path: Path | None,
    protected_inputs: list[Path] | None = None,
) -> dict[str, object]:
    compiled_resolved = compiled_dir.resolve()
    output_resolved = output_dir.resolve()
    all_protected = [compiled_resolved, *(protected_inputs or [])]
    validate_outputs_disjoint(all_protected, output_resolved, archive_path)
    sources = _locate_compiled_bundles(compiled_resolved)

    output_resolved.parent.mkdir(parents=True, exist_ok=True)
    staging_dir = Path(tempfile.mkdtemp(prefix=".xvc-export-stage-", dir=output_resolved.parent))
    try:
        for expected_name, source_bundle in sources.items():
            copy_regular_tree(source_bundle, staging_dir / expected_name)
        manifest = build_coreml_v2_manifest(staging_dir)
        manifest_path = staging_dir / "manifest.json"
        manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=False) + "\n", encoding="utf-8")
        atomic_replace_dir(staging_dir, output_resolved)
    except Exception:
        shutil.rmtree(staging_dir, ignore_errors=True)
        raise

    summary: dict[str, object] = {
        "runtime_dir": str(output_resolved),
        "file_count": len(manifest["files"]),
        "disk_bytes": sum(int(entry["size"]) for entry in manifest["files"]),
    }
    if archive_path is not None:
        digest = package_archive(output_resolved, archive_path.resolve())
        summary["archive_path"] = str(archive_path.resolve())
        summary["archive_bytes"] = archive_path.resolve().stat().st_size
        summary["archive_sha256"] = digest
    return summary


def convert_from_checkpoints(
    xvc_repo: Path,
    xvc_config: Path,
    xvc_ckpt: Path,
    compiled_dir: Path,
) -> Path:
    """Convert upstream PyTorch X-VC checkpoint into the 3 compiled Core ML bundles."""
    import coremltools as ct
    import numpy as np
    import torch
    import torch.nn as nn
    import torch.nn.functional as F

    xvc_repo = xvc_repo.resolve()
    xvc_config = xvc_config.resolve()
    xvc_ckpt = xvc_ckpt.resolve()
    if not xvc_repo.is_dir():
        raise FileNotFoundError(f"X-VC repo directory not found: {xvc_repo}")
    if not xvc_config.is_file():
        raise FileNotFoundError(f"X-VC config file not found: {xvc_config}")
    if not xvc_ckpt.is_file():
        raise FileNotFoundError(f"X-VC checkpoint not found: {xvc_ckpt}")

    sys.path.insert(0, str(xvc_repo))
    os.environ.setdefault("HF_HUB_OFFLINE", "1")
    from bins.infer_utils import load_xvc

    def remove_all_weight_norms(module: nn.Module) -> None:
        for child in module.modules():
            if hasattr(child, "parametrizations") and "weight" in child.parametrizations:
                torch.nn.utils.parametrize.remove_parametrizations(child, "weight")
            else:
                with suppress(ValueError):
                    torch.nn.utils.remove_weight_norm(child)

    class PlainSnake1d(nn.Module):
        def __init__(self, alpha: nn.Parameter):
            super().__init__()
            self.alpha = nn.Parameter(alpha.detach().clone())

        def forward(self, x: torch.Tensor) -> torch.Tensor:
            inv_alpha = torch.reciprocal(self.alpha + 1e-9)
            s = torch.sin(self.alpha * x)
            return x + inv_alpha * (s * s)

    def replace_scripted_snake(module: nn.Module) -> None:
        for name, child in list(module.named_children()):
            if child.__class__.__name__ == "Snake1d":
                setattr(module, name, PlainSnake1d(child.alpha))
            else:
                replace_scripted_snake(child)

    class CleanWhisperMelConv(nn.Module):
        def __init__(self, mel_filters_np: np.ndarray):
            super().__init__()
            n_fft = 400
            n = np.arange(n_fft, dtype=np.float64)
            win = 0.5 - 0.5 * np.cos(2.0 * np.pi * n / n_fft)
            k = np.arange(n_fft // 2 + 1, dtype=np.float64)[:, None]
            angles = 2.0 * np.pi * k * n[None, :] / n_fft
            cos_basis = (np.cos(angles) * win[None, :]).astype(np.float32)[:, None, :]
            sin_basis = (-np.sin(angles) * win[None, :]).astype(np.float32)[:, None, :]
            self.register_buffer("cos_w", torch.from_numpy(cos_basis))
            self.register_buffer("sin_w", torch.from_numpy(sin_basis))
            self.register_buffer("mel_fb", torch.from_numpy(mel_filters_np.astype(np.float32)))
            self.hop = 160

        def forward(self, wav_b1t: torch.Tensor) -> torch.Tensor:
            x = F.pad(wav_b1t, (200, 200), mode="reflect")
            re = F.conv1d(x, self.cos_w, stride=self.hop)[:, :, :-1]
            im = F.conv1d(x, self.sin_w, stride=self.hop)[:, :, :-1]
            power = re * re + im * im
            mel = torch.matmul(power.permute(0, 2, 1), self.mel_fb).permute(0, 2, 1)
            log_spec = torch.log10(torch.clamp(mel, min=1e-10))
            max_val = torch.amax(log_spec, dim=(1, 2), keepdim=True)
            log_spec = torch.maximum(log_spec, max_val - 8.0)
            return (log_spec + 4.0) / 4.0

    class CleanWhisperVQEncoder(nn.Module):
        def __init__(self, orig_enc: nn.Module):
            super().__init__()
            self.conv1 = orig_enc.conv1
            self.conv2 = orig_enc.conv2
            self.register_buffer("embed_pos", orig_enc.embed_positions.weight.detach().clone())
            self.layers = orig_enc.layers
            self.register_buffer("codebook_w", orig_enc.codebook.weight.detach().clone())
            self.register_buffer("codebook_sqr", torch.sum(orig_enc.codebook.weight.detach().clone() ** 2, dim=1))

        def forward(self, mel_nct: torch.Tensor) -> torch.Tensor:
            x = F.gelu(self.conv1(mel_nct))
            x = F.gelu(self.conv2(x))
            x = x.permute(0, 2, 1)
            x = x + self.embed_pos[: x.shape[1]]
            for layer in self.layers:
                residual = x
                h = layer.self_attn_layer_norm(x)
                attn = layer.self_attn
                batch, seq_len, dim = h.shape
                q = attn.q_proj(h).view(batch, seq_len, attn.num_heads, attn.head_dim).transpose(1, 2)
                k = attn.k_proj(h).view(batch, seq_len, attn.num_heads, attn.head_dim).transpose(1, 2)
                v = attn.v_proj(h).view(batch, seq_len, attn.num_heads, attn.head_dim).transpose(1, 2)
                probs = F.softmax(torch.matmul(q * attn.scaling, k.transpose(-2, -1)), dim=-1)
                out = torch.matmul(probs, v).transpose(1, 2).reshape(batch, seq_len, dim)
                x = residual + attn.out_proj(out)
                residual = x
                h = F.gelu(layer.fc1(layer.final_layer_norm(x)))
                x = residual + layer.fc2(h)
            x = F.avg_pool1d(x.permute(0, 2, 1), kernel_size=4, stride=4).permute(0, 2, 1)
            x_flat = x.reshape(-1, x.shape[-1])
            x_sqr = torch.sum(x_flat * x_flat, dim=1, keepdim=True)
            dists = x_sqr + self.codebook_sqr.unsqueeze(0) - 2.0 * torch.matmul(x_flat, self.codebook_w.t())
            ids = torch.argmin(dists, dim=1)
            return F.embedding(ids, self.codebook_w).reshape(x.shape[0], x.shape[1], -1).permute(0, 2, 1)

    class CleanAcousticQuantizer(nn.Module):
        def __init__(self, orig_aq: nn.Module):
            super().__init__()
            self.in_project = orig_aq.in_project
            self.out_project = orig_aq.out_project
            cb = orig_aq.codebook.weight.detach().clone()
            cb_norm = F.normalize(cb, dim=1)
            self.register_buffer("cb_raw", cb)
            self.register_buffer("cb_norm", cb_norm)
            self.register_buffer("cb_norm_sqr", torch.sum(cb_norm * cb_norm, dim=1))

        def forward(self, z: torch.Tensor) -> torch.Tensor:
            z_e = self.in_project(z)
            batch, dim, frames = z_e.shape
            enc = F.normalize(z_e.permute(0, 2, 1).reshape(-1, dim), dim=1)
            enc_sqr = torch.sum(enc * enc, dim=1, keepdim=True)
            dist = enc_sqr - 2.0 * torch.matmul(enc, self.cb_norm.t()) + self.cb_norm_sqr.unsqueeze(0)
            idx = torch.argmin(dist, dim=1)
            z_q = F.embedding(idx, self.cb_raw).reshape(batch, frames, dim).permute(0, 2, 1)
            return self.out_project(z_q)

    class CleanAcousticConverter(nn.Module):
        def __init__(self, orig_ac: nn.Module, max_pos: int = 1024):
            super().__init__()
            self.orig = orig_ac
            self.register_buffer("freqs_cis", orig_ac.input_embed.freqs_cis.detach().clone())
            inv_freq = orig_ac.rotary_embed.inv_freq.detach().clone().float()
            t = torch.arange(max_pos, dtype=torch.float32)
            freqs = torch.outer(t, inv_freq)
            freqs = torch.stack((freqs, freqs), dim=-1).reshape(max_pos, -1)
            self.register_buffer("rope_cos", torch.cos(freqs))
            self.register_buffer("rope_sin", torch.sin(freqs))

        def _apply_rope(self, x: torch.Tensor, cos: torch.Tensor, sin: torch.Tensor) -> torch.Tensor:
            rot_dim = cos.shape[-1]
            x_rot = x[..., :rot_dim]
            x_unrot = x[..., rot_dim:]
            batch, frames, _ = x_rot.shape
            pairs = x_rot.reshape(batch, frames, rot_dim // 2, 2)
            rotated = torch.stack((-pairs[..., 1], pairs[..., 0]), dim=-1).reshape(batch, frames, rot_dim)
            return torch.cat([x_rot * cos.unsqueeze(0) + rotated * sin.unsqueeze(0), x_unrot], dim=-1)

        def forward(
            self, acoustic_latent: torch.Tensor, frame_cond: torch.Tensor, spk_cond: torch.Tensor
        ) -> torch.Tensor:
            ie = self.orig.input_embed
            x = ie.linear_x(acoustic_latent.permute(0, 2, 1))
            x = ie.conv_pos_embed_x(x) + x
            c = ie.linear_cond(frame_cond.permute(0, 2, 1))
            tc = c.shape[1]
            c = c + self.freqs_cis[:tc].unsqueeze(0)
            c = ie.conv_pos_embed_cond(c) + c
            tx = x.shape[1]
            cos_x, sin_x = self.rope_cos[:tx], self.rope_sin[:tx]
            cos_c, sin_c = self.rope_cos[:tc], self.rope_sin[:tc]
            batch = x.shape[0]
            for blk in self.orig.transformer_blocks:
                norm_c = blk.attn_norm_c(c)
                norm_x, gate_msa, shift_mlp, scale_mlp, gate_mlp = blk.attn_norm_x(x, spk_cond)
                attn = blk.attn
                q = self._apply_rope(attn.to_q(norm_x), cos_x, sin_x)
                k = self._apply_rope(attn.to_k(norm_x), cos_x, sin_x)
                v = attn.to_v(norm_x)
                qc = self._apply_rope(attn.to_q_c(norm_c), cos_c, sin_c)
                kc = self._apply_rope(attn.to_k_c(norm_c), cos_c, sin_c)
                vc = attn.to_v_c(norm_c)
                heads = attn.heads
                head_dim = attn.inner_dim // heads
                q_all = torch.cat([q, qc], dim=1).reshape(batch, -1, heads, head_dim).transpose(1, 2)
                k_all = torch.cat([k, kc], dim=1).reshape(batch, -1, heads, head_dim).transpose(1, 2)
                v_all = torch.cat([v, vc], dim=1).reshape(batch, -1, heads, head_dim).transpose(1, 2)
                probs = F.softmax(torch.matmul(q_all * (head_dim**-0.5), k_all.transpose(-2, -1)), dim=-1)
                out = torch.matmul(probs, v_all).transpose(1, 2).reshape(batch, -1, heads * head_dim)
                x_attn = attn.to_out[0](out[:, :tx, :])
                if not blk.context_pre_only:
                    c = c + attn.to_out_c(out[:, tx:, :])
                    c = c + blk.ff_c(blk.ff_norm_c(c))
                x = x + gate_msa.unsqueeze(1) * x_attn
                h = blk.ff_norm_x(x) * (1.0 + scale_mlp.unsqueeze(1)) + shift_mlp.unsqueeze(1)
                x = x + gate_mlp.unsqueeze(1) * blk.ff_x(h)
            return self.orig.proj_out(self.orig.norm_out(x, spk_cond)).permute(0, 2, 1)

    class XVCStage1Acoustic(nn.Module):
        def __init__(self, ac_enc: nn.Module, clean_aq: nn.Module):
            super().__init__()
            self.ac_enc = ac_enc
            self.clean_aq = clean_aq

        def forward(self, source_wav: torch.Tensor) -> torch.Tensor:
            return self.clean_aq(self.ac_enc(source_wav))

    class XVCStage2Main(nn.Module):
        def __init__(self, mel_mod, sem_mod, sem_adapter, prenet, ac_mod, ac_dec):
            super().__init__()
            self.mel_mod = mel_mod
            self.sem_mod = sem_mod
            self.sem_adapter = sem_adapter
            self.prenet = prenet
            self.ac_mod = ac_mod
            self.ac_dec = ac_dec

        def forward(
            self,
            source_wav: torch.Tensor,
            acoustic_quantized: torch.Tensor,
            spk_emb: torch.Tensor,
            frame_condition: torch.Tensor,
        ) -> torch.Tensor:
            mel = self.mel_mod(source_wav)
            sem = self.sem_adapter(self.sem_mod(mel))
            x = self.prenet(torch.cat([sem, acoustic_quantized], dim=1))
            x = self.ac_mod(x, frame_condition, spk_emb)
            return self.ac_dec(x)

    _, model, _ = load_xvc(str(xvc_config), str(xvc_ckpt), 0, False)
    model = model.cpu().eval()
    remove_all_weight_norms(model)
    replace_scripted_snake(model)

    stage1 = XVCStage1Acoustic(model.acoustic_encoder, CleanAcousticQuantizer(model.acoustic_quantizer)).eval()
    stage2 = XVCStage2Main(
        CleanWhisperMelConv(model.semantic_encoder.feature_extractor.mel_filters),
        CleanWhisperVQEncoder(model.semantic_encoder.encoder),
        model.semantic_adapter,
        model.prenet,
        CleanAcousticConverter(model.acoustic_converter),
        model.acoustic_decoder,
    ).eval()
    speaker_mod = model.speaker_encoder.model.cpu().eval()

    sw = torch.zeros((1, 1, 10_240), dtype=torch.float32)
    spk = torch.zeros((1, 192), dtype=torch.float32)
    frm = torch.zeros((1, 128, 253), dtype=torch.float32)
    fbank = torch.zeros((1, 500, 80), dtype=torch.float32)

    compiled_dir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="xvc-mlpkg-") as pkg_tmp:
        pkg_root = Path(pkg_tmp)

        with torch.no_grad():
            aq = stage1(sw)
            traced_s1 = torch.jit.trace(stage1, (sw,), strict=False)
            traced_s2 = torch.jit.trace(stage2, (sw, aq, spk, frm), strict=False)
            traced_spk = torch.jit.trace(speaker_mod, (fbank,), strict=False)

        ml_s1 = ct.convert(
            traced_s1,
            inputs=[ct.TensorType(name="source_wav", shape=(1, 1, 10_240), dtype=np.float32)],
            outputs=[ct.TensorType(name="acoustic_quantized", dtype=np.float32)],
            convert_to="mlprogram",
            compute_precision=ct.precision.FLOAT32,
            minimum_deployment_target=ct.target.macOS14,
        )
        s1_pkg = pkg_root / "xvc_acoustic_fp32.mlpackage"
        ml_s1.save(str(s1_pkg))

        ml_s2 = ct.convert(
            traced_s2,
            inputs=[
                ct.TensorType(name="source_wav", shape=(1, 1, 10_240)),
                ct.TensorType(name="acoustic_quantized", shape=(1, 1024, 32)),
                ct.TensorType(name="spk_emb", shape=(1, 192)),
                ct.TensorType(name="frame_condition", shape=(1, 128, 253)),
            ],
            outputs=[ct.TensorType(name="converted_wav")],
            convert_to="mlprogram",
            compute_precision=ct.precision.FLOAT16,
            minimum_deployment_target=ct.target.macOS14,
        )
        s2_pkg = pkg_root / "xvc_main_fp16.mlpackage"
        ml_s2.save(str(s2_pkg))

        ml_spk = ct.convert(
            traced_spk,
            inputs=[ct.TensorType(name="fbank", shape=(1, ct.RangeDim(32, 1500, default=500), 80))],
            outputs=[ct.TensorType(name="spk_emb")],
            convert_to="mlprogram",
            compute_precision=ct.precision.FLOAT16,
            minimum_deployment_target=ct.target.macOS14,
        )
        spk_pkg = pkg_root / "xvc_eres2net_fp16.mlpackage"
        ml_spk.save(str(spk_pkg))

        for pkg in (s1_pkg, s2_pkg, spk_pkg):
            subprocess.run(
                ["xcrun", "coremlcompiler", "compile", str(pkg), str(compiled_dir)],
                check=True,
                encoding="utf-8",
            )
    return compiled_dir


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument(
        "--from-compiled-dir",
        type=Path,
        help="Directory containing xvc_acoustic_fp32.mlmodelc, xvc_main_fp16.mlmodelc, and xvc_eres2net_fp16.mlmodelc",
    )
    mode.add_argument(
        "--from-checkpoints",
        action="store_true",
        help="Convert upstream PyTorch xvc.pt checkpoint via coremltools before assembling manifest",
    )
    parser.add_argument("--xvc-repo", type=Path, default=None, help="Path to Jerrister/X-VC repository checkout")
    parser.add_argument("--xvc-config", type=Path, default=None, help="Path to X-VC YAML config")
    parser.add_argument("--xvc-ckpt", type=Path, default=None, help="Path to xvc.pt checkpoint")
    parser.add_argument(
        "--output-dir",
        type=Path,
        required=True,
        help="Destination directory for assembled schema v2 Core ML runtime + manifest.json",
    )
    parser.add_argument(
        "--archive",
        type=Path,
        default=None,
        help="Optional release archive path (.tar.gz recommended for native macOS extraction)",
    )
    args = parser.parse_args()

    if args.from_checkpoints:
        if not (args.xvc_repo and args.xvc_config and args.xvc_ckpt):
            parser.error("--from-checkpoints requires --xvc-repo, --xvc-config, and --xvc-ckpt")
        protected = [args.xvc_repo.resolve(), args.xvc_config.resolve(), args.xvc_ckpt.resolve()]
        validate_outputs_disjoint(protected, args.output_dir, args.archive)
        with tempfile.TemporaryDirectory(prefix="xvc-compiled-") as compiled_tmp:
            compiled = convert_from_checkpoints(args.xvc_repo, args.xvc_config, args.xvc_ckpt, Path(compiled_tmp))
            summary = assemble_from_compiled(compiled, args.output_dir, args.archive, protected_inputs=protected)
    else:
        summary = assemble_from_compiled(args.from_compiled_dir, args.output_dir, args.archive)

    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
