# X-VC Core ML Offline Exporter & Packager

This directory holds the reproducible offline tool that converts upstream PyTorch X-VC weights into Sonlo's 2-stage hybrid-precision Core ML runtime (schema v2 `coreml`) and packages a deterministic `.tar.gz` release archive for the built-in F6 macOS installer.

## Model Architecture

| Bundle | Precision | Compute Units | Role |
| --- | --- | --- | --- |
| `xvc_acoustic_fp32.mlmodelc` | FP32 | `.cpuAndGPU` | Stage 1: `acoustic_encoder` + `CleanAcousticQuantizer` (`[1, 1, 10240] -> [1, 1024, 32]`) |
| `xvc_main_fp16.mlmodelc` | FP16 | `.cpuAndGPU` | Stage 2: Whisper Mel Conv + VQ + `acoustic_converter` + `acoustic_decoder` (`-> [1, 1, 10240]`) |
| `xvc_eres2net_fp16.mlmodelc` | FP16 | `.cpuAndNeuralEngine` | Enrollment speaker encoder (`fbank [1, T, 80] -> spk_emb [1, 192]`) |

## Usage

### 1. Convert directly from PyTorch checkpoints (requires `torch`, `coremltools`, `xcrun coremlcompiler`)

```bash
python3 scripts/xvc-coreml-export/export_xvc_coreml.py \
  --from-checkpoints \
  --xvc-repo /path/to/X-VC \
  --xvc-config /path/to/xvc.yaml \
  --xvc-ckpt /path/to/xvc.pt \
  --output-dir /tmp/sonlo-xvc-coreml-v2 \
  --archive /tmp/sonlo-xvc-coreml-v2.tar.gz
```

### 2. Assemble & package from already-compiled `.mlmodelc` bundles (stdlib Python only)

```bash
python3 scripts/xvc-coreml-export/export_xvc_coreml.py \
  --from-compiled-dir /path/to/compiled_models \
  --output-dir /tmp/sonlo-xvc-coreml-v2 \
  --archive /tmp/sonlo-xvc-coreml-v2.tar.gz
```

The script prints the assembled file count, disk bytes, `.tar.gz` archive size, and deterministic `archive_sha256` to pin in `XvcArtifactDescriptor.defaultCoreMLV2` (`.tar.gz` is extracted natively by macOS `/usr/bin/tar` via `libarchive` + `zlib` with zero external binary dependencies).
