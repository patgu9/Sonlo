#!/usr/bin/env python3
"""Executable architecture, dependency-boundary, non-goal, and test-hygiene gate for Sonlo.

Replaces unstructured prose rules with deterministic CI checks:
  1. Workspace crate license == Apache-2.0 and `[lints] workspace = true`.
  2. Strict unidirectional crate dependency boundaries (`sonlo-core`, `sonlo-audio`, `sonlo-ai`, `sonlo-cli`).
  3. `#![forbid(unsafe_code)]` in pure-Rust crates (`sonlo-core`, `sonlo-ai`).
  4. `AudioBackend` and `RealtimeTranslator` traits defined only in `crates/sonlo-core/src/traits.rs`.
  5. Non-goal guard: `"speechConfig"` never emitted in non-test production Rust code.
  6. Test pyramid hygiene:
     - No flat `*_tdd.rs` / `*_functional.rs` files under `crates/*/tests/`.
     - Every integration suite dir under `crates/*/tests/<suite>/` (except `common`) has `main.rs`.
     - `#[ignore]` is mandatory on every `e2e_live` test and forbidden in offline (`L0`-`L2`) tests.
     - Every test function has a `/// [TC-...]` doc tag and behavioral snake_case name (`>= 2` underscores).
     - No bare `std::env::temp_dir()` + manual `remove_dir_all` cleanup outside a `Drop` impl.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from collections import Counter
from dataclasses import dataclass
from datetime import date
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

FORBIDDEN_DEPS: dict[str, set[str]] = {
    "sonlo-core": {
        "cpal",
        "tokio",
        "tokio-tungstenite",
        "rustls",
        "coreaudio-sys",
        "core-foundation-sys",
        "rubato",
        "ringbuf",
        "clap",
        "sonlo-audio",
        "sonlo-ai",
        "sonlo-cli",
    },
    "sonlo-audio": {
        "tokio-tungstenite",
        "rustls",
        "zeroize",
        "clap",
        "sonlo-ai",
        "sonlo-cli",
    },
    "sonlo-ai": {
        "cpal",
        "coreaudio-sys",
        "core-foundation-sys",
        "rubato",
        "ringbuf",
        "clap",
        "sonlo-audio",
        "sonlo-cli",
    },
    "sonlo-cli": {"cpal", "coreaudio-sys", "core-foundation-sys"},
}

PURE_RUST_NO_UNSAFE_CRATES = ("sonlo-core", "sonlo-ai")


@dataclass(frozen=True)
class LegacySuppression:
    max_count: int
    reason: str
    expires: date


LEGACY_SUPPRESSION_EXPIRY = date.fromisoformat("2027-06-30")
ALLOWED_PROD_SUPPRESSIONS = {
    ("crates/sonlo-ai/src/client.rs", "deprecated"): LegacySuppression(
        1, "Preserve the existing rustls provider initialization.", LEGACY_SUPPRESSION_EXPIRY
    ),
    ("crates/sonlo-ai/src/client.rs", "clippy::too_many_arguments"): LegacySuppression(
        1, "Preserve the frame handler's explicit session inputs.", LEGACY_SUPPRESSION_EXPIRY
    ),
    ("crates/sonlo-ai/src/credentials.rs", "clippy::implicit_hasher"): LegacySuppression(
        2, "Allow callers to pass None without a hasher type annotation.", LEGACY_SUPPRESSION_EXPIRY
    ),
    ("crates/sonlo-core/src/state_machine.rs", "clippy::needless_pass_by_value"): LegacySuppression(
        1, "Keep owned input consistent with preflight.", LEGACY_SUPPRESSION_EXPIRY
    ),
    ("crates/sonlo-core/src/transcript.rs", "clippy::too_many_arguments"): LegacySuppression(
        1, "Preserve explicit transcript generations and fragment metadata.", LEGACY_SUPPRESSION_EXPIRY
    ),
}

RUST_NON_CODE = re.compile(
    r'//[^\n]*|/\*|(?<!\w)(?:br|cr|r)(?P<raw_hashes>#{0,255})"|"(?:\\[\s\S]|[^"\\])*"'
    r"|'(?:\\(?:u\{[0-9a-fA-F_]+\}|x[0-9a-fA-F]{2}|[^\n])|[^'\\\n])'"
)
RUST_BLOCK_COMMENT_MARKER = re.compile(r"/\*|\*/")


def mask_source(text: str) -> str:
    return re.sub(r"[^\n]", " ", text)


def strip_comments_and_strings(text: str) -> str:
    """Blank Rust comments and literals while preserving offsets and line numbers."""
    code: list[str] = []
    pos = 0
    while match := RUST_NON_CODE.search(text, pos):
        end = match.end()
        if match.group() == "/*":
            depth = 1
            for marker in RUST_BLOCK_COMMENT_MARKER.finditer(text, end):
                depth += 1 if marker.group() == "/*" else -1
                if depth == 0:
                    end = marker.end()
                    break
            else:
                end = len(text)
        elif (hashes := match.group("raw_hashes")) is not None:
            terminator = '"' + hashes
            close = text.find(terminator, end)
            end = len(text) if close == -1 else close + len(terminator)
        code.append(text[pos : match.start()])
        code.append(mask_source(text[match.start() : end]))
        pos = end
    code.append(text[pos:])
    return "".join(code)


def check_cargo_metadata(root: Path, errors: list[str]) -> None:
    proc = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=root,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        errors.append(f"Cargo.lock: `cargo metadata --locked` failed (manifest/lockfile drift): {proc.stderr.strip()}")
        return
    meta = json.loads(proc.stdout)
    workspace_ids = set(meta.get("workspace_members", []))
    copyleft_re = re.compile(r"\b(?:A|L)?GPL\b", re.IGNORECASE)

    for pkg in meta.get("packages", []):
        name = pkg["name"]
        lic = (pkg.get("license") or "").strip()

        if pkg["id"] not in workspace_ids:
            # Verify transitive Cargo dependencies are not sole-licensed under GPL/LGPL/AGPL.
            if lic:
                or_branches = [branch.strip() for branch in re.split(r"\s+OR\s+|/", lic)]
                if or_branches and all(copyleft_re.search(branch) for branch in or_branches):
                    errors.append(
                        f"Cargo.lock: transitive dependency `{name}` has copyleft-only license `{lic}` (TR9)."
                    )
            continue

        manifest_path = Path(pkg["manifest_path"])
        rel_manifest = manifest_path.relative_to(root)

        if lic != "Apache-2.0":
            errors.append(f"{rel_manifest}: workspace crate `{name}` must declare Apache-2.0 license.")

        manifest_text = manifest_path.read_text(encoding="utf-8")
        if not re.search(r"(?m)^\[lints\]\s*\n\s*workspace\s*=\s*true\b", manifest_text):
            errors.append(f"{rel_manifest}: crate `{name}` must inherit `[lints] workspace = true`.")

        forbidden = FORBIDDEN_DEPS.get(name, set())
        for dep in pkg.get("dependencies", []):
            dep_name = dep["name"]
            if dep_name not in forbidden:
                continue
            if name == "sonlo-cli":
                errors.append(
                    f"{rel_manifest}: crate `sonlo-cli` must not depend on `{dep_name}`; route physical mic capture through "
                    "`sonlo_audio::capture::PhysicalMicCapture` and HAL ops through `sonlo-audio`."
                )
            else:
                errors.append(f"{rel_manifest}: crate `{name}` must not depend on `{dep_name}` (boundary violation).")

    for crate in PURE_RUST_NO_UNSAFE_CRATES:
        lib_rs = root / "crates" / crate / "src" / "lib.rs"
        if not lib_rs.is_file() or "#![forbid(unsafe_code)]" not in lib_rs.read_text(encoding="utf-8"):
            errors.append(
                f"crates/{crate}/src/lib.rs: pure-Rust crate `{crate}` must declare `#![forbid(unsafe_code)]`."
            )


def extract_balanced_braces(text: str, open_brace_idx: int) -> str | None:
    """Return contents inside `{ ... }` starting at `open_brace_idx`, ignoring strings/comments."""
    if open_brace_idx < 0 or open_brace_idx >= len(text) or text[open_brace_idx] != "{":
        return None
    depth = 0
    i = open_brace_idx
    n = len(text)
    in_str = False
    in_line_comment = False
    in_block_comment = 0
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if in_line_comment:
            if ch == "\n":
                in_line_comment = False
            i += 1
            continue
        if in_block_comment > 0:
            if ch == "/" and nxt == "*":
                in_block_comment += 1
                i += 2
                continue
            if ch == "*" and nxt == "/":
                in_block_comment -= 1
                i += 2
                continue
            i += 1
            continue
        if in_str:
            if ch == "\\":
                i += 2
                continue
            if ch == '"':
                in_str = False
            i += 1
            continue
        if ch == "/" and nxt == "/":
            in_line_comment = True
            i += 2
            continue
        if ch == "/" and nxt == "*":
            in_block_comment = 1
            i += 2
            continue
        if ch == '"':
            in_str = True
            i += 1
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return text[open_brace_idx + 1 : i]
        i += 1
    return None


def split_prod_and_test_code(text: str) -> tuple[str, str]:
    """Strip only balanced `#[cfg(test)]` items instead of discarding the entire file tail."""
    cfg_re = re.compile(r"(?m)^[ \t]*#\[\s*cfg\s*\(\s*test\s*\)\s*\]")
    prod_parts: list[str] = []
    test_parts: list[str] = []
    pos = 0
    n = len(text)

    while pos < n:
        match = cfg_re.search(text, pos)
        if not match:
            prod_parts.append(text[pos:])
            break

        prod_parts.append(text[pos : match.start()])
        cursor = match.end()
        # Skip subsequent attributes/whitespace before the item body.
        while cursor < n:
            ws = re.match(r"\s*(?:#\[[^\]]*\]\s*|//[^\n]*\n\s*)*", text[cursor:])
            if ws and ws.end() > 0:
                cursor += ws.end()
            break

        # Advance to either `{` (balanced block item) or `;` (use/extern/type/const item).
        item_end = cursor
        while item_end < n and text[item_end] not in "{;":
            item_end += 1

        if item_end < n and text[item_end] == ";":
            end_pos = item_end + 1
        elif item_end < n and text[item_end] == "{":
            body = extract_balanced_braces(text, item_end)
            end_pos = item_end + 2 + len(body) if body is not None else n
        else:
            end_pos = n

        item = text[match.start() : end_pos]
        test_parts.append(item)
        prod_parts.append(mask_source(item))
        pos = end_pos

    return "".join(prod_parts), "".join(test_parts)


def strip_cfg_test_tail(text: str) -> str:
    return split_prod_and_test_code(text)[0]


def check_prod_lint_suppressions(root: Path, errors: list[str]) -> None:
    attr_re = re.compile(r"#\s*!?\s*\[\s*(?:allow|expect)\s*\(([^()]*)\)\s*\]")
    lint_re = re.compile(r"\w+(?:\s*::\s*\w+)*")
    observed: Counter[tuple[str, str]] = Counter()
    for rs_file in sorted(root.glob("crates/*/src/**/*.rs")):
        rel = rs_file.relative_to(root).as_posix()
        code = strip_comments_and_strings(rs_file.read_text(encoding="utf-8"))
        prod_text = split_prod_and_test_code(code)[0]
        for attr in attr_re.finditer(prod_text):
            for item in attr.group(1).split(","):
                if not lint_re.fullmatch(item.strip()):
                    continue
                lint = re.sub(r"\s+", "", item)
                key = (rel, lint)
                observed[key] += 1
                entry = ALLOWED_PROD_SUPPRESSIONS.get(key)
                if entry is None or observed[key] > entry.max_count:
                    line = prod_text.count("\n", 0, attr.start()) + 1
                    errors.append(
                        f"{rel}:{line}: {lint} suppression is unallowlisted or exceeds its limit; "
                        "fix the underlying code or signature instead of adding a lint suppression "
                        "(e.g., pass Copy types by value; never add suppressions to match a test signature). "
                        "For unavoidable external/FFI constraints, add an expiring allowlist entry in "
                        "scripts/check-architecture.py (`ALLOWED_PROD_SUPPRESSIONS`) with explicit human approval."
                    )

    today = date.today()
    for key, entry in ALLOWED_PROD_SUPPRESSIONS.items():
        rel, lint = key
        if today > entry.expires:
            errors.append(
                f"{rel}: {lint} suppression expired on {entry.expires} ({entry.reason}). "
                "Fix the underlying code and remove the expired ALLOWED_PROD_SUPPRESSIONS entry."
            )
        if root == ROOT and observed[key] < entry.max_count:
            errors.append(
                f"{rel}: stale ALLOWED_PROD_SUPPRESSIONS entry for {lint}: observed {observed[key]} "
                f"of {entry.max_count}. Reduce max_count to the observed count or remove the entry."
            )


def check_traits_and_nongoals(root: Path, errors: list[str]) -> None:
    canonical_traits = root / "crates/sonlo-core/src/traits.rs"
    trait_re = re.compile(r"\btrait\s+(AudioBackend|RealtimeTranslator)\b")
    found_traits: set[str] = set()

    for rs_file in sorted((root / "crates").rglob("*.rs")):
        rel = rs_file.relative_to(root)
        text = rs_file.read_text(encoding="utf-8")
        prod_text = strip_cfg_test_tail(text)

        for match in trait_re.finditer(prod_text):
            if rs_file != canonical_traits:
                errors.append(
                    f"{rel}: `trait {match.group(1)}` must only be defined in `crates/sonlo-core/src/traits.rs`."
                )
            else:
                found_traits.add(match.group(1))

        if "/tests/" not in f"/{rel.as_posix()}" and '"speechConfig"' in prod_text:
            errors.append(f"{rel}: production code must omit `speechConfig` to preserve default original voiceprint.")

        if re.search(r"\bapi_key\s*:\s*String\b", prod_text):
            errors.append(
                f"{rel}: pass API keys as `Zeroizing<String>` or `&str`, never owned `api_key: String` (TR26)."
            )

    # Recurring failure mode guards derived from empirical ablation:
    # 1. CoreStateMachine::transition_to must enforce SafetyGate silence/capture invariant via debug_assert!.
    sm_path = root / "crates/sonlo-core/src/state_machine.rs"
    sm_text = sm_path.read_text(encoding="utf-8")
    tr_match = re.search(r"fn\s+transition_to\b.*?^    \}", sm_text, re.S | re.M)
    if not tr_match or "debug_assert!" not in tr_match.group(0) or "is_capture_open" not in tr_match.group(0):
        errors.append(
            "crates/sonlo-core/src/state_machine.rs: `transition_to` must enforce SafetyGate non-audio silence & capture closure via `debug_assert!`."
        )

    # 2. SimulateScreenLock (SIGHUP) must invoke force_release_ptt synchronously BEFORE teardown.
    ptt_path = root / "crates/sonlo-cli/src/ptt.rs"
    ptt_text = ptt_path.read_text(encoding="utf-8")
    lock_header = re.search(r"UserControl::SimulateScreenLock\s*=>\s*\{", ptt_text)
    lock_body = extract_balanced_braces(ptt_text, lock_header.end() - 1) if lock_header else None
    if lock_body is None:
        errors.append(
            "crates/sonlo-cli/src/ptt.rs: missing `UserControl::SimulateScreenLock => { ... }` handler (TR19)."
        )
    else:
        pos_force = lock_body.find("force_release_ptt")
        teardown_positions = [
            p for tok in ("flush_barge_in", "clear_all", "close_connection") if (p := lock_body.find(tok)) != -1
        ]
        if pos_force == -1 or not teardown_positions or pos_force > min(teardown_positions):
            errors.append(
                "crates/sonlo-cli/src/ptt.rs: `UserControl::SimulateScreenLock` must invoke `force_release_ptt` synchronously before buffer/connection teardown (TR19)."
            )

    for expected in ("AudioBackend", "RealtimeTranslator"):
        if expected not in found_traits:
            errors.append(f"crates/sonlo-core/src/traits.rs: missing canonical `trait {expected}` definition.")


def check_test_hygiene(root: Path, errors: list[str]) -> None:
    for crate_dir in sorted((root / "crates").iterdir()):
        tests_dir = crate_dir / "tests"
        if not tests_dir.is_dir():
            continue
        for entry in sorted(tests_dir.iterdir()):
            rel = entry.relative_to(root)
            if entry.is_file() and entry.suffix == ".rs":
                if entry.name.endswith(("_tdd.rs", "_functional.rs")):
                    errors.append(f"{rel}: monolithic flat test file forbidden; use `tests/<suite>/main.rs`.")
            elif entry.is_dir() and entry.name != "common" and not (entry / "main.rs").is_file():
                errors.append(f"{rel}: integration test suite directory must contain `main.rs`.")

    test_attr_re = re.compile(r"^\s*#\[(?:tokio::)?test(?:\s*\([^)]*\))?\]")
    fn_re = re.compile(r"\bfn\s+([a-zA-Z0-9_]+)\s*\(")

    for rs_file in sorted((root / "crates").rglob("*.rs")):
        rel = rs_file.relative_to(root)
        rel_str = rel.as_posix()
        text = rs_file.read_text(encoding="utf-8")
        lines = text.splitlines()
        is_live = "/tests/e2e_live/" in f"/{rel_str}"

        for idx, line in enumerate(lines):
            if not test_attr_re.match(line):
                continue

            back_window = lines[max(0, idx - 8) : idx]
            near_window = lines[max(0, idx - 3) : min(len(lines), idx + 4)]
            fwd_window = lines[idx : min(len(lines), idx + 6)]

            has_tc = any("[TC-" in item for item in back_window)
            has_ignore = any("#[ignore" in item for item in near_window)
            fn_name = None
            for candidate in fwd_window:
                match = fn_re.search(candidate)
                if match:
                    fn_name = match.group(1)
                    break

            if not has_tc:
                errors.append(f"{rel}:{idx + 1} ({fn_name}): test must include a `/// [TC-...]` doc-comment tag.")
            if fn_name and fn_name.count("_") < 2:
                errors.append(
                    f"{rel}:{idx + 1} ({fn_name}): test name must follow `<subject>_<scenario>_<expected_outcome>`."
                )
            if is_live and not has_ignore:
                errors.append(f"{rel}:{idx + 1} ({fn_name}): every L3 `e2e_live` test must be marked `#[ignore]`.")
            if not is_live and has_ignore:
                errors.append(f"{rel}:{idx + 1} ({fn_name}): offline L0-L2 tests must not be marked `#[ignore]`.")

        # Ensure tests using std::env::temp_dir() clean up via a Drop guard instead of bare remove_dir_all.
        if "std::env::temp_dir()" in text and "remove_dir_all" in text and "impl Drop for" not in text:
            errors.append(
                f"{rel}: tests creating temporary directories with `temp_dir()` must use a `Drop` guard for cleanup."
            )

        # Forbid process-global tracing subscriber installation in test code (causes flaky parallel test races).
        test_portion = text if "/tests/" in f"/{rel_str}" else split_prod_and_test_code(text)[1]
        if re.search(r"tracing::subscriber::set_global_default|tracing_subscriber::fmt\(\)\s*\.try_init", test_portion):
            errors.append(
                f"{rel}: tests must use scoped `tracing::subscriber::with_default` instead of process-global subscriber init."
            )


def main() -> int:
    checks = {
        "metadata": check_cargo_metadata,
        "traits": check_traits_and_nongoals,
        "suppressions": check_prod_lint_suppressions,
        "test_hygiene": check_test_hygiene,
    }
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=ROOT, help="repository or extracted Git archive to check")
    parser.add_argument("--check", choices=("all", *checks), default="all")
    args = parser.parse_args()
    root = args.root.resolve()
    errors: list[str] = []
    for name, check in checks.items():
        if args.check in ("all", name):
            check(root, errors)

    if errors:
        print("[arch] ERROR: Architectural or test-hygiene check failed:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print("[arch] OK: Crate boundaries, non-goals, and test hygiene checks passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
