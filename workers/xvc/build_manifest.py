import argparse
import hashlib
import json
from pathlib import Path


def build(root, args):
    files = []
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            raise ValueError("runtime symlink")
        if path.is_dir() or path == root / "manifest.json":
            continue
        if not path.is_file():
            raise ValueError("non-regular runtime file")
        with path.open("rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        files.append(dict(path=path.relative_to(root).as_posix(), size=path.stat().st_size, sha256=digest))
    if not {args.interpreter, args.entrypoint} <= {item["path"] for item in files}:
        raise ValueError("missing interpreter or entrypoint")
    return dict(
        schema_version=1,
        protocol_version=1,
        model_id=args.model_id,
        model_version=args.model_version,
        feature_version=args.feature_version,
        interpreter=args.interpreter,
        entrypoint=args.entrypoint,
        files=files,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("--model-id", default="xvc")
    parser.add_argument("--model-version", required=True)
    parser.add_argument("--feature-version", type=int, default=1)
    parser.add_argument("--interpreter", required=True)
    parser.add_argument("--entrypoint", required=True)
    args = parser.parse_args()
    (args.root / "manifest.json").write_text(json.dumps(build(args.root, args), indent=2) + "\n", encoding="utf-8")
