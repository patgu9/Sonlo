#!/usr/bin/env python3
"""Executable architecture, dependency-boundary, non-goal, and test-hygiene gate for Sonlo.

Replaces unstructured prose rules with deterministic CI checks:
  1. Workspace crate license == GPL-3.0-only and `[lints] workspace = true`.
  2. Strict unidirectional crate dependency boundaries (`sonlo-core`, `sonlo-audio`, `sonlo-ai`, `sonlo-runtime`, `sonlo-ffi`, `sonlo-cli`).
  3. `#![forbid(unsafe_code)]` in pure-Rust crates (`sonlo-core`, `sonlo-ai`, `sonlo-runtime`, `sonlo-ffi`).
  4. `AudioBackend` and `RealtimeTranslator` traits defined only in `crates/sonlo-core/src/traits.rs`.
  5. Only an explicit prebuilt voice can set `"speechConfig"` in Live setup.
  6. Test pyramid hygiene:
     - No flat `*_tdd.rs` / `*_functional.rs` files under `crates/*/tests/`.
     - Every integration suite dir under `crates/*/tests/<suite>/` (except `common`) has `main.rs`.
     - `#[ignore]` is mandatory on every `e2e_live` test and forbidden in offline (`L0`-`L2`) tests.
     - Every test function has a `/// [TC-...]` doc tag and behavioral snake_case name (`>= 2` underscores).
     - No bare `std::env::temp_dir()` + manual `remove_dir_all` cleanup outside a `Drop` impl.
  7. Production lint suppressions are limited to expiring legacy entries.
  8. Real-time audio callbacks avoid locks, allocations, blocking I/O, and logging.
  9. Screen lock synchronously releases PTT and mutes physical capture before teardown.
  10. Direct `cpal::default_host()` calls are isolated inside `crates/sonlo-audio/src/platform/mod.rs`.
  11. Python scripts enforce explicit UTF-8 encoding and `.gitattributes` enforces LF line endings.
  12. macOS Swift isolation, secret handling, Rust contract parity, packaging and UI safety.
  13. Production structs holding sensitive fields must not `#[derive(Debug)]`; manual redacting `fmt::Debug` is required.
"""

from __future__ import annotations

import argparse
import ast
import json
import plistlib
import re
import subprocess
import sys
from collections import Counter
from collections.abc import Iterator
from dataclasses import dataclass
from datetime import date
from pathlib import Path
from xml.parsers.expat import ExpatError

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
        "sonlo-runtime",
        "sonlo-ffi",
        "sonlo-cli",
    },
    "sonlo-audio": {
        "tokio-tungstenite",
        "rustls",
        "zeroize",
        "clap",
        "sonlo-ai",
        "sonlo-runtime",
        "sonlo-ffi",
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
        "sonlo-runtime",
        "sonlo-ffi",
        "sonlo-cli",
    },
    "sonlo-runtime": {
        "clap",
        "cpal",
        "coreaudio-sys",
        "core-foundation-sys",
        "libc",
        "sonlo-ffi",
        "sonlo-cli",
    },
    "sonlo-ffi": {
        "clap",
        "cpal",
        "coreaudio-sys",
        "core-foundation-sys",
        "libc",
        "sonlo-cli",
    },
    "sonlo-cli": {"cpal", "coreaudio-sys", "core-foundation-sys", "sonlo-ffi"},
}

PURE_RUST_NO_UNSAFE_CRATES = ("sonlo-core", "sonlo-ai", "sonlo-runtime", "sonlo-ffi")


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


def strip_comments_and_strings(text: str, *, keep_c_abi: bool = False, keep_strings: bool = False) -> str:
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
        token = text[match.start() : end]
        if keep_strings and not token.startswith(("//", "/*")):
            code.append(token)
        else:
            code.append(token if keep_c_abi and token in ('"C"', '"C-unwind"', '"system"') else mask_source(token))
        pos = end
    code.append(text[pos:])
    return "".join(code)


GPLV3_INCOMPATIBLE_LICENSE_RE = re.compile(
    r"\b(?:GPL-2\.0-only|LGPL-2\.0-only|CDDL|EPL-1\.0|MS-PL|MPL-1\.1|OpenSSL|SSPL|BUSL)\b",
    re.IGNORECASE,
)


def _is_gplv3_incompatible_spdx(expr: str) -> bool:
    tokens = re.findall(r"\(|\)|\bAND\b|\bOR\b|/|[^()/\s]+", expr)
    if not tokens:
        return False
    pos = 0

    def parse_or() -> bool:
        nonlocal pos
        result = parse_and()
        while pos < len(tokens) and tokens[pos] in ("OR", "/"):
            pos += 1
            rhs = parse_and()
            result = result and rhs
        return result

    def parse_and() -> bool:
        nonlocal pos
        result = parse_atom()
        while pos < len(tokens) and tokens[pos] == "AND":
            pos += 1
            rhs = parse_atom()
            result = result or rhs
        return result

    def parse_atom() -> bool:
        nonlocal pos
        if pos < len(tokens) and tokens[pos] == "(":
            pos += 1
            result = parse_or()
            if pos < len(tokens) and tokens[pos] == ")":
                pos += 1
            return result
        atom_parts: list[str] = []
        while pos < len(tokens) and tokens[pos] not in ("(", ")", "AND", "OR", "/"):
            atom_parts.append(tokens[pos])
            pos += 1
        if not atom_parts:
            return False
        return bool(GPLV3_INCOMPATIBLE_LICENSE_RE.search(" ".join(atom_parts)))

    return parse_or()


def check_cargo_metadata(root: Path, errors: list[str]) -> None:
    proc = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=root,
        capture_output=True,
        text=True,
        encoding="utf-8",
    )
    if proc.returncode != 0:
        errors.append(f"Cargo.lock: `cargo metadata --locked` failed (manifest/lockfile drift): {proc.stderr.strip()}")
        return
    meta = json.loads(proc.stdout)
    workspace_ids = set(meta.get("workspace_members", []))

    for pkg in meta.get("packages", []):
        name = pkg["name"]
        lic = (pkg.get("license") or "").strip()

        if pkg["id"] not in workspace_ids:
            if lic and _is_gplv3_incompatible_spdx(lic):
                errors.append(f"Cargo.lock: transitive dependency `{name}` has GPLv3-incompatible license `{lic}`.")
            continue

        manifest_path = Path(pkg["manifest_path"])
        rel_manifest = manifest_path.relative_to(root)

        if lic != "GPL-3.0-only":
            errors.append(f"{rel_manifest}: workspace crate `{name}` must declare GPL-3.0-only license.")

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


def closing_delimiter_index(code: str, start: int) -> int | None:
    opening = code[start]
    closing = {"(": ")", "[": "]", "{": "}"}[opening]
    depth = 1
    for index in range(start + 1, len(code)):
        if code[index] == opening:
            depth += 1
        elif code[index] == closing:
            depth -= 1
            if depth == 0:
                return index
    return None


def closing_generic_index(code: str, start: int) -> int | None:
    generic_token = re.compile(r"->|[<>({\[]")
    depth = 1
    pos = start + 1
    while match := generic_token.search(code, pos):
        token = match.group()
        pos = match.end()
        if token == "<":
            depth += 1
        elif token == ">":
            depth -= 1
            if depth == 0:
                return match.start()
        elif token != "->":
            group_end = closing_delimiter_index(code, match.start())
            if group_end is None:
                return None
            pos = group_end + 1
    return None


def find_top_level_token(code: str, start: int, end: int, token: str) -> int | None:
    token_or_group = re.compile(re.escape(token) + r"|::\s*<|[({\[]")
    while match := token_or_group.search(code, start, end):
        if match.group() == token:
            return match.start()
        if match.group().startswith("::"):
            group_end = closing_generic_index(code, match.end() - 1)
        else:
            group_end = closing_delimiter_index(code, match.start())
        if group_end is None:
            break
        start = group_end + 1
    return None


def comma_separated_items(code: str, start: int, end: int) -> Iterator[tuple[int, int]]:
    while (comma := find_top_level_token(code, start, end, ",")) is not None:
        yield start, comma
        start = comma + 1
    yield start, end


def split_prod_and_test_code(text: str) -> tuple[str, str]:
    """Strip only balanced `#[cfg(test)]` items instead of discarding the entire file tail."""
    cfg_re = re.compile(r"(?m)^[ \t]*#\[\s*cfg\s*\(\s*test\s*\)\s*\]")
    prod_parts: list[str] = []
    test_parts: list[str] = []
    pos = 0
    n = len(text)
    code = strip_comments_and_strings(text)

    while pos < n:
        match = cfg_re.search(code, pos)
        if not match:
            prod_parts.append(text[pos:])
            break

        prod_parts.append(text[pos : match.start()])
        cursor = match.end()
        attrs = re.match(r"\s*(?:#\[[^\]]*\]\s*)*", code[cursor:])
        if attrs:
            cursor += attrs.end()

        # Advance to either `{` (balanced block item) or `;` (use/extern/type/const item).
        item_end = cursor
        while item_end < n and code[item_end] not in "{;":
            item_end += 1

        if item_end < n and code[item_end] == ";":
            end_pos = item_end + 1
        elif item_end < n and code[item_end] == "{":
            close = closing_delimiter_index(code, item_end)
            end_pos = close + 1 if close is not None else n
        else:
            end_pos = n

        item = text[match.start() : end_pos]
        test_parts.append(item)
        prod_parts.append(mask_source(item))
        pos = end_pos

    return "".join(prod_parts), "".join(test_parts)


def strip_cfg_test_tail(text: str) -> str:
    return split_prod_and_test_code(text)[0]


SUPPRESSION_ATTR = re.compile(r"\s*(allow|expect|cfg_attr)\s*\(")
LINT_NAME = re.compile(r"\w+(?:\s*::\s*\w+)*")


def suppressed_lints(code: str, start: int, end: int) -> Iterator[str]:
    attr = SUPPRESSION_ATTR.match(code, start, end)
    if attr is None:
        return
    close = closing_delimiter_index(code, attr.end() - 1)
    if close is None or close >= end:
        return

    items = comma_separated_items(code, attr.end(), close)
    if attr.group(1) == "cfg_attr":
        condition_start, condition_end = next(items)
        if code[condition_start:condition_end].strip() != "test":
            for item_start, item_end in items:
                yield from suppressed_lints(code, item_start, item_end)
        return

    for item_start, item_end in items:
        item = code[item_start:item_end].strip()
        if LINT_NAME.fullmatch(item):
            yield re.sub(r"\s+", "", item)


def check_prod_lint_suppressions(root: Path, errors: list[str]) -> None:
    attr_re = re.compile(r"#\s*!?\s*\[")
    observed: Counter[tuple[str, str]] = Counter()
    for rs_file in sorted(root.glob("crates/*/src/**/*.rs")):
        rel = rs_file.relative_to(root).as_posix()
        prod_text = strip_comments_and_strings(split_prod_and_test_code(rs_file.read_text(encoding="utf-8"))[0])
        for attr in attr_re.finditer(prod_text):
            end = closing_delimiter_index(prod_text, attr.end() - 1)
            if end is None:
                continue
            for lint in suppressed_lints(prod_text, attr.end(), end):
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


RT_TOKEN_PATTERNS = {
    ".lock(": r"\.\s*lock\s*\(",
    ".try_lock(": r"\.\s*try_lock\s*\(",
    "Mutex::": r"\bMutex\s*::",
    "RwLock::": r"\bRwLock\s*::",
    "Condvar::": r"\bCondvar\s*::",
    "thread::sleep": r"\bthread\s*::\s*sleep\b",
    "std::fs": r"\bstd\s*::\s*fs\b",
    "File::": r"\bFile\s*::",
    "std::io::": r"\bstd\s*::\s*io\s*::",
    "TcpStream::": r"\bTcpStream\s*::",
    "UdpSocket::": r"\bUdpSocket\s*::",
    "Command::": r"\bCommand\s*::",
    ".recv(": r"\.\s*recv\s*\(",
    ".recv_timeout(": r"\.\s*recv_timeout\s*\(",
    "Vec::new": r"\bVec\s*::\s*(?:<[^<>]*>\s*::\s*)?new\b",
    "Vec::with_capacity": r"\bVec\s*::\s*(?:<[^<>]*>\s*::\s*)?with_capacity\b",
    "vec![": r"\bvec\s*!\s*[\[({]",
    "format!(": r"\bformat\s*!\s*[\[({]",
    ".to_string(": r"\.\s*to_string\s*\(",
    ".to_owned(": r"\.\s*to_owned\s*\(",
    ".collect(": r"\.\s*collect\s*(?:::\s*<[^(){};]*>\s*)?\(",
    ".to_vec(": r"\.\s*to_vec\s*\(",
    "String::from": r"\bString\s*::\s*from\b",
    "String::new": r"\bString\s*::\s*new\b",
    "Arc::new": r"\bArc\s*::\s*(?:<[^<>]*>\s*::\s*)?new\b",
    ".extend_from_slice(": r"\.\s*extend_from_slice\s*\(",
    ".push(": r"\.\s*push\s*\(",
    "Box::new": r"\bBox\s*::\s*(?:<[^<>]*>\s*::\s*)?new\b",
    "extract_channel_zero(": r"\bextract_channel_zero\s*\(",
    "tracing::": r"\btracing\s*::",
    "println!(": r"\bprintln\s*!\s*[\[({]",
    "eprintln!(": r"\beprintln\s*!\s*[\[({]",
    "dbg!(": r"\bdbg\s*!\s*[\[({]",
    "log::": r"\blog\s*::",
}
RT_FORBIDDEN_TOKENS = {token: re.compile(pattern) for token, pattern in RT_TOKEN_PATTERNS.items()}


def rt_callback_bodies(code: str) -> Iterator[tuple[str, int, int]]:
    c_fn = re.compile(r'\bextern\s+"(?:C(?:-unwind)?|system)"\s+fn\s+(\w+)\s*')
    params_start = re.compile(r"\s*\(")
    body_or_declaration = re.compile(r"[{;]")
    for callback in c_fn.finditer(code):
        after_name = callback.end()
        if code.startswith("<", after_name):
            generics_end = closing_generic_index(code, after_name)
            if generics_end is None:
                continue
            after_name = generics_end + 1
        params = params_start.match(code, after_name)
        if params is None:
            continue
        params_end = closing_delimiter_index(code, params.end() - 1)
        if params_end is None:
            continue
        body = body_or_declaration.search(code, params_end + 1)
        if body is not None and body.group() == "{":
            body_end = closing_delimiter_index(code, body.start())
            if body_end is not None:
                yield callback.group(1), body.end(), body_end

    stream = re.compile(r"\.\s*(build_(?:input|output)_stream(?:_raw)?)(?:\s*::\s*<[^<>]*>)?\s*\(")
    closure_start = re.compile(r"\s*(?:move\s+)?\|")
    for call in stream.finditer(code):
        args_end = closing_delimiter_index(code, call.end() - 1)
        if args_end is None:
            continue
        config_end = find_top_level_token(code, call.end(), args_end, ",")
        if config_end is None:
            continue
        data_start = config_end + 1
        if call.group(1).endswith("_raw"):
            format_end = find_top_level_token(code, data_start, args_end, ",")
            if format_end is None:
                continue
            data_start = format_end + 1
        data = closure_start.match(code, data_start, args_end)
        if data is None:
            continue
        params_end = find_top_level_token(code, data.end(), args_end, "|")
        if params_end is None:
            continue
        body_start = params_end + 1
        body_end = find_top_level_token(code, body_start, args_end, ",")
        yield call.group(1), body_start, body_end if body_end is not None else args_end


CPAL_FORBIDDEN_SYMBOLS = ("default_host", "host_from_id", "available_hosts", "WasapiHost")
CPAL_FORBIDDEN_SYMBOL_RE = "|".join(CPAL_FORBIDDEN_SYMBOLS)
CPAL_FORBIDDEN_FUNC_RE = r"(?:default_host|host_from_id|available_hosts)"


def _collect_use_tree_bindings(tree: str, parent_seg: str) -> set[str]:
    tree = tree.strip()
    if not tree or tree == "*":
        return set()
    if tree.startswith("{"):
        close = closing_delimiter_index(tree, 0)
        if close is not None:
            bindings: set[str] = set()
            for item_start, item_end in comma_separated_items(tree, 1, close):
                bindings |= _collect_use_tree_bindings(tree[item_start:item_end], parent_seg)
            return bindings
    brace_idx = tree.find("{")
    if brace_idx != -1:
        close = closing_delimiter_index(tree, brace_idx)
        if close is not None:
            prefix = tree[:brace_idx].strip()
            segs = [seg.strip() for seg in prefix.split("::") if seg.strip()]
            next_parent = segs[-1] if segs else parent_seg
            return _collect_use_tree_bindings(tree[brace_idx : close + 1], next_parent)
    as_match = re.search(r"\bas\s+([A-Za-z_][A-Za-z0-9_]*)\s*$", tree)
    if as_match:
        alias = as_match.group(1)
        return {alias} if alias != "_" else set()
    segs = [seg.strip() for seg in tree.split("::") if seg.strip()]
    if not segs:
        return set()
    last = segs[-1]
    seg = (segs[-2] if len(segs) >= 2 else parent_seg) if last == "self" else last
    if seg not in ("_", "self", "*") and seg not in CPAL_FORBIDDEN_SYMBOLS and seg[0].islower():
        return {seg}
    return set()


def _collect_cpal_aliases(code: str) -> set[str]:
    aliases: set[str] = {"cpal"}
    while True:
        alias_pattern = "|".join(re.escape(alias) for alias in sorted(aliases))
        new_aliases: set[str] = set()
        direct_alias_re = re.compile(
            rf"\b(?:use\s+(?:::\s*)?|extern\s+crate\s+)(?:{alias_pattern})"
            r"(?:\s*::\s*[A-Za-z_][A-Za-z0-9_]*)*\s+as\s+([A-Za-z_][A-Za-z0-9_]*)\b"
        )
        self_alias_re = re.compile(
            rf"\buse\s+(?:::\s*)?(?:{alias_pattern})(?:\s*::\s*[A-Za-z_][A-Za-z0-9_]*)*"
            r"\s*::\s*\{[^;]*\bself\s+as\s+([A-Za-z_][A-Za-z0-9_]*)\b"
        )
        grouped_alias_re = re.compile(
            rf"\buse\s+(?:::\s*)?\{{[^;]*\b(?:{alias_pattern})"
            r"(?:\s*::\s*[A-Za-z_][A-Za-z0-9_]*)*\s+as\s+([A-Za-z_][A-Za-z0-9_]*)\b"
        )
        for pattern in (direct_alias_re, self_alias_re, grouped_alias_re):
            for match in pattern.finditer(code):
                alias = match.group(1)
                if alias != "_":
                    new_aliases.add(alias)
        use_path_re = re.compile(rf"\buse\s+(?:::\s*)?({alias_pattern})\s*::")
        for match in use_path_re.finditer(code):
            stmt_end = code.find(";", match.end())
            tree = code[match.end() : len(code) if stmt_end == -1 else stmt_end]
            new_aliases |= _collect_use_tree_bindings(tree, match.group(1))
        root_group_re = re.compile(r"\buse\s+(?:::\s*)?\{")
        root_item_re = re.compile(rf"^({alias_pattern})\s*::")
        for match in root_group_re.finditer(code):
            close = closing_delimiter_index(code, match.end() - 1)
            if close is None:
                continue
            for item_start, item_end in comma_separated_items(code, match.end(), close):
                item = code[item_start:item_end].strip()
                item_match = root_item_re.match(item)
                if item_match:
                    new_aliases |= _collect_use_tree_bindings(item[item_match.end() :], item_match.group(1))
        if new_aliases <= aliases:
            return aliases
        aliases |= new_aliases


def check_cpal_host_isolation(root: Path, errors: list[str]) -> None:
    allowed_rel = "crates/sonlo-audio/src/platform/mod.rs"
    wasapi_host_re = re.compile(r"\bWasapiHost\s*::")
    trailing_sep_re = re.compile(r"(?:::|\.)\s*$")
    rename_func_re = re.compile(rf"\b{CPAL_FORBIDDEN_FUNC_RE}\s+as\s+([A-Za-z_][A-Za-z0-9_]*)\b")

    for rs_file in sorted(root.glob("crates/**/*.rs")):
        rel = rs_file.relative_to(root).as_posix()
        if rel == allowed_rel:
            continue
        code = strip_comments_and_strings(rs_file.read_text(encoding="utf-8"))
        cpal_aliases = _collect_cpal_aliases(code)
        alias_pattern = "|".join(re.escape(alias) for alias in sorted(cpal_aliases))

        cpal_path_re = re.compile(
            rf"\b(?:{alias_pattern})\s*::(?:\s*[A-Za-z0-9_]+\s*::)*\s*(?:{CPAL_FORBIDDEN_SYMBOL_RE})\b"
        )
        cpal_import_re = re.compile(
            rf"\buse\s+(?:::\s*)?(?:{alias_pattern})\s*::[^;]*\b(?:{CPAL_FORBIDDEN_SYMBOL_RE})\b"
        )
        cpal_glob_import_re = re.compile(rf"\buse\s+(?:::\s*)?(?:{alias_pattern})\s*::[^;]*\*")

        hit_lines: set[int] = set()
        for match in cpal_path_re.finditer(code):
            hit_lines.add(code.count("\n", 0, match.start()) + 1)
        for match in wasapi_host_re.finditer(code):
            hit_lines.add(code.count("\n", 0, match.start()) + 1)

        has_forbidden_import = False
        bare_fn_names: set[str] = set()
        for match in cpal_import_re.finditer(code):
            hit_lines.add(code.count("\n", 0, match.start()) + 1)
            has_forbidden_import = True
            stmt_end = code.find(";", match.start())
            stmt = code[match.start() : len(code) if stmt_end == -1 else stmt_end]
            for rename in rename_func_re.finditer(stmt):
                if rename.group(1) != "_":
                    bare_fn_names.add(rename.group(1))

        if has_forbidden_import or cpal_glob_import_re.search(code):
            bare_fn_names.update(("default_host", "host_from_id", "available_hosts"))
        if bare_fn_names:
            bare_fn_re = re.compile(rf"\b(?:{'|'.join(re.escape(name) for name in sorted(bare_fn_names))})\s*\(")
            for match in bare_fn_re.finditer(code):
                if not trailing_sep_re.search(code, 0, match.start()):
                    hit_lines.add(code.count("\n", 0, match.start()) + 1)

        for line in sorted(hit_lines):
            errors.append(
                f"{rel}:{line}: direct cpal host construction (`default_host` / `host_from_id` / "
                "`available_hosts` / `WasapiHost`) is forbidden outside "
                "`crates/sonlo-audio/src/platform/mod.rs`; use `crate::platform::with_cpal_host` "
                "so Windows WASAPI host queries stay pinned to the persistent STA worker."
            )

    platform_mod = root / allowed_rel
    platform_code = (
        strip_comments_and_strings(split_prod_and_test_code(platform_mod.read_text(encoding="utf-8"))[0])
        if platform_mod.is_file()
        else ""
    )
    if not (
        re.search(r"\bwindows\s*::\s*run_on_wasapi_sta\b", platform_code)
        and re.search(r"\bfn\s+with_cpal_host\b", platform_code)
    ):
        errors.append(
            "crates/sonlo-audio/src/platform/mod.rs: platform seam must define `fn with_cpal_host` "
            "and route Windows host queries through `windows::run_on_wasapi_sta`."
        )


SUBPROCESS_TEXT_FUNCS = frozenset({"run", "Popen", "check_output", "check_call"})
SUBPROCESS_FORBIDDEN_FUNCS = frozenset({"getoutput", "getstatusoutput"})
NON_TEXT_OPEN_MODULES = frozenset(
    {"wave", "gzip", "tarfile", "zipfile", "bz2", "lzma", "os", "webbrowser", "sqlite3", "shelve", "dbm"}
)
PATH_CLASS_NAMES = frozenset({"Path", "PosixPath", "WindowsPath"})
UTF8_ENCODING_NAMES = frozenset({"utf-8", "utf8", "utf-8-sig"})


def _has_utf8_encoding(expr: ast.expr | None) -> bool:
    if expr is None:
        return False
    if isinstance(expr, ast.Constant):
        if not isinstance(expr.value, str):
            return False
        return expr.value.strip().lower().replace("_", "-") in UTF8_ENCODING_NAMES
    return True


def _is_falsy_constant(expr: ast.expr) -> bool:
    return isinstance(expr, ast.Constant) and (expr.value is False or expr.value is None)


def _check_open_call_encoding(
    node: ast.Call,
    kwargs: dict[str, ast.expr],
    *,
    rel: str,
    label: str,
    mode_pos: int,
    encoding_pos: int,
    errors: list[str],
) -> None:
    mode_expr = kwargs.get("mode")
    if mode_expr is None and len(node.args) > mode_pos:
        mode_expr = node.args[mode_pos]
    if isinstance(mode_expr, ast.Constant) and isinstance(mode_expr.value, str) and "b" in mode_expr.value:
        return
    encoding_expr = kwargs.get("encoding")
    if encoding_expr is None and len(node.args) > encoding_pos:
        encoding_expr = node.args[encoding_pos]
    if not _has_utf8_encoding(encoding_expr):
        errors.append(
            f'{rel}:{node.lineno}: text-mode `{label}` must specify `encoding="utf-8"` for Windows CP1252 portability.'
        )


def check_windows_portability(root: Path, errors: list[str]) -> None:
    for subdir in ("scripts", "tests"):
        base = root / subdir
        if not base.is_dir():
            continue
        for py_file in sorted(base.rglob("*.py")):
            rel = py_file.relative_to(root).as_posix()
            tree = ast.parse(py_file.read_text(encoding="utf-8"), filename=rel)

            subprocess_modules: set[str] = set()
            imported_subprocess_fns: dict[str, str] = {}
            imported_forbidden_subprocess_fns: dict[str, str] = {}
            io_modules: set[str] = set()
            imported_io_open: set[str] = set()
            non_text_open_modules: set[str] = set(NON_TEXT_OPEN_MODULES)
            path_classes: set[str] = set()

            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    for alias in node.names:
                        bound = alias.asname or alias.name
                        if alias.name == "subprocess":
                            subprocess_modules.add(bound)
                        elif alias.name == "io":
                            io_modules.add(bound)
                        elif alias.name in NON_TEXT_OPEN_MODULES:
                            non_text_open_modules.add(bound)
                elif isinstance(node, ast.ImportFrom):
                    if node.module == "subprocess":
                        for alias in node.names:
                            if alias.name == "*":
                                for fn_name in SUBPROCESS_TEXT_FUNCS:
                                    imported_subprocess_fns[fn_name] = fn_name
                                for fn_name in SUBPROCESS_FORBIDDEN_FUNCS:
                                    imported_forbidden_subprocess_fns[fn_name] = fn_name
                            elif alias.name in SUBPROCESS_TEXT_FUNCS:
                                imported_subprocess_fns[alias.asname or alias.name] = alias.name
                            elif alias.name in SUBPROCESS_FORBIDDEN_FUNCS:
                                imported_forbidden_subprocess_fns[alias.asname or alias.name] = alias.name
                    elif node.module == "io":
                        for alias in node.names:
                            if alias.name == "open":
                                imported_io_open.add(alias.asname or alias.name)
                    elif node.module == "pathlib":
                        for alias in node.names:
                            if alias.name in PATH_CLASS_NAMES:
                                path_classes.add(alias.asname or alias.name)

            calls = sorted(
                (node for node in ast.walk(tree) if isinstance(node, ast.Call)),
                key=lambda node: (node.lineno, node.col_offset),
            )
            for node in calls:
                kwargs = {kw.arg: kw.value for kw in node.keywords if kw.arg is not None}

                forbidden_subprocess_call: str | None = None
                if (
                    isinstance(node.func, ast.Attribute)
                    and isinstance(node.func.value, ast.Name)
                    and node.func.value.id in subprocess_modules
                    and node.func.attr in SUBPROCESS_FORBIDDEN_FUNCS
                ):
                    forbidden_subprocess_call = f"{node.func.value.id}.{node.func.attr}"
                elif isinstance(node.func, ast.Name) and node.func.id in imported_forbidden_subprocess_fns:
                    forbidden_subprocess_call = node.func.id

                if forbidden_subprocess_call is not None:
                    errors.append(
                        f"{rel}:{node.lineno}: `{forbidden_subprocess_call}(...)` always uses the OS locale encoding; "
                        'use `subprocess.run(..., text=True, encoding="utf-8")` instead for Windows CP1252 portability.'
                    )
                    continue

                call_name: str | None = None
                if (
                    isinstance(node.func, ast.Attribute)
                    and isinstance(node.func.value, ast.Name)
                    and node.func.value.id in subprocess_modules
                    and node.func.attr in SUBPROCESS_TEXT_FUNCS
                ):
                    call_name = f"{node.func.value.id}.{node.func.attr}"
                elif isinstance(node.func, ast.Name) and node.func.id in imported_subprocess_fns:
                    call_name = node.func.id

                if call_name is not None:
                    text_mode = any(
                        key in kwargs and not _is_falsy_constant(kwargs[key]) for key in ("text", "universal_newlines")
                    )
                    if text_mode and not _has_utf8_encoding(kwargs.get("encoding")):
                        errors.append(
                            f"{rel}:{node.lineno}: `{call_name}(..., text=True)` must specify "
                            '`encoding="utf-8"` so Windows CP1252 locales never raise `UnicodeDecodeError`.'
                        )
                    continue

                if isinstance(node.func, ast.Name) and (node.func.id == "open" or node.func.id in imported_io_open):
                    _check_open_call_encoding(
                        node,
                        kwargs,
                        rel=rel,
                        label=f"{node.func.id}(...)",
                        mode_pos=1,
                        encoding_pos=3,
                        errors=errors,
                    )
                    continue

                if isinstance(node.func, ast.Attribute) and node.func.attr == "open":
                    if isinstance(node.func.value, ast.Name) and node.func.value.id in io_modules:
                        _check_open_call_encoding(
                            node,
                            kwargs,
                            rel=rel,
                            label=f"{node.func.value.id}.open(...)",
                            mode_pos=1,
                            encoding_pos=3,
                            errors=errors,
                        )
                    elif isinstance(node.func.value, ast.Name) and node.func.value.id in non_text_open_modules:
                        continue
                    elif isinstance(node.func.value, ast.Name) and node.func.value.id in path_classes:
                        _check_open_call_encoding(
                            node,
                            kwargs,
                            rel=rel,
                            label=f"{node.func.value.id}.open(...)",
                            mode_pos=1,
                            encoding_pos=3,
                            errors=errors,
                        )
                    else:
                        _check_open_call_encoding(
                            node,
                            kwargs,
                            rel=rel,
                            label=".open(...)",
                            mode_pos=0,
                            encoding_pos=2,
                            errors=errors,
                        )
                    continue

                if isinstance(node.func, ast.Attribute) and node.func.attr in ("read_text", "write_text"):
                    attr = node.func.attr
                    encoding_expr = kwargs.get("encoding")
                    if encoding_expr is None:
                        if attr == "read_text" and len(node.args) >= 1:
                            encoding_expr = node.args[0]
                        elif attr == "write_text" and len(node.args) >= 2:
                            encoding_expr = node.args[1]
                    if not _has_utf8_encoding(encoding_expr):
                        errors.append(
                            f"{rel}:{node.lineno}: `.{attr}(...)` must specify "
                            '`encoding="utf-8"` for Windows CP1252 portability.'
                        )

    rustfmt_toml = root / "rustfmt.toml"
    if rustfmt_toml.is_file() and re.search(
        r'(?m)^\s*newline_style\s*=\s*"Unix"\s*(?:#.*)?$', rustfmt_toml.read_text(encoding="utf-8")
    ):
        gitattributes = root / ".gitattributes"
        has_lf_rule = False
        if gitattributes.is_file():
            attr_text = gitattributes.read_text(encoding="utf-8")
            has_lf_rule = bool(re.search(r"(?m)^\s*(?:\*|\*\.rs)\s+.*\beol=lf\b", attr_text))
        if not has_lf_rule:
            errors.append(
                'rustfmt.toml: `newline_style = "Unix"` requires `.gitattributes` to enforce `eol=lf` '
                "(e.g. `* text=auto eol=lf`) so Windows `core.autocrlf=true` checkouts do not break `cargo fmt --check`."
            )


def check_rt_audio_callbacks(root: Path, errors: list[str]) -> None:
    for rs_file in sorted(root.glob("crates/*/src/**/*.rs")):
        rel = rs_file.relative_to(root)
        prod_text = split_prod_and_test_code(rs_file.read_text(encoding="utf-8"))[0]
        code = strip_comments_and_strings(prod_text, keep_c_abi=True)
        for cb_label, start, end in rt_callback_bodies(code):
            for token, pattern in RT_FORBIDDEN_TOKENS.items():
                for violation in pattern.finditer(code, start, end):
                    line = code.count("\n", 0, violation.start()) + 1
                    errors.append(
                        f"{rel}:{line} (`{cb_label}`): real-time audio callback must not use `{token}` (INV-6); "
                        "use lock-free `ringbuf::HeapRb` SPSC rings, pre-allocated buffers, and `Atomic*` counters "
                        "(or `sonlo_audio::capture::PhysicalMicCapture` for mic input)."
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
            allowed = """
                if let Some(voice) = req.voice_name {
                    setup["generationConfig"]["speechConfig"] = json!({
                        "voiceConfig": { "prebuiltVoiceConfig": { "voiceName": voice.0 } }
                    });
                }
            """
            normalized = " ".join(prod_text.split())
            if rel.as_posix() != "crates/sonlo-ai/src/protocol.rs" or (
                '"speechConfig"' in normalized.replace(" ".join(allowed.split()), "", 1)
            ):
                errors.append(f"{rel}: only an explicit prebuilt Live voice may set `speechConfig`.")

        if re.search(r"\bapi_key\s*:\s*String\b", prod_text):
            errors.append(
                f"{rel}: pass API keys as `Zeroizing<String>` or `&str`, never owned `api_key: String` (TR26)."
            )

    sm_path = root / "crates/sonlo-core/src/state_machine.rs"
    sm_text = sm_path.read_text(encoding="utf-8")
    tr_match = re.search(r"fn\s+transition_to\b.*?^    \}", sm_text, re.S | re.M)
    if not tr_match or "debug_assert!" not in tr_match.group(0) or "is_capture_open" not in tr_match.group(0):
        errors.append(
            "crates/sonlo-core/src/state_machine.rs: `transition_to` must enforce SafetyGate non-audio silence & capture closure via `debug_assert!`."
        )

    session_path = root / "crates/sonlo-runtime/src/session.rs"
    session_text = strip_comments_and_strings(session_path.read_text(encoding="utf-8"))
    lock_header = re.search(r"SessionCommand::ScreenLock\s*=>\s*\{", session_text)
    lock_end = closing_delimiter_index(session_text, lock_header.end() - 1) if lock_header else None
    if lock_header is None or lock_end is None:
        errors.append(
            "crates/sonlo-runtime/src/session.rs: missing `SessionCommand::ScreenLock => { ... }` handler (TR19)."
        )
    else:
        lock_body = session_text[lock_header.end() : lock_end]
        force = re.search(r"\.\s*force_release_ptt\s*\(", lock_body)
        mute = re.search(r"\.\s*set_capture_active\s*\(\s*false\s*,?\s*\)", lock_body)
        teardown = re.search(
            r"(?:\bpreroll\s*\.\s*reset_idle|\.\s*(?:flush_barge_in|clear_all|close_connection))\s*\(", lock_body
        )
        deferred = re.compile(r"\b(?:(?:tokio|thread)\s*::\s*spawn|async)\b")
        if not (
            force
            and mute
            and teardown
            and force.start() < mute.start() < teardown.start()
            and not deferred.search(lock_body, 0, mute.end())
        ):
            errors.append(
                "crates/sonlo-runtime/src/session.rs: `SessionCommand::ScreenLock` must invoke `force_release_ptt` "
                "then `PhysicalMicCapture::set_capture_active(false)` synchronously before buffer/connection "
                "teardown (INV-4, TR19)."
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

        if "std::env::temp_dir()" in text and "remove_dir_all" in text and "impl Drop for" not in text:
            errors.append(
                f"{rel}: tests creating temporary directories with `temp_dir()` must use a `Drop` guard for cleanup."
            )

        # Parallel tests can race to install a process-wide tracing subscriber.
        test_portion = text if "/tests/" in f"/{rel_str}" else split_prod_and_test_code(text)[1]
        if re.search(r"tracing::subscriber::set_global_default|tracing_subscriber::fmt\(\)\s*\.try_init", test_portion):
            errors.append(
                f"{rel}: tests must use scoped `tracing::subscriber::with_default` instead of process-global subscriber init."
            )


DERIVE_ATTR = re.compile(r"\s*(derive|cfg_attr)\s*\(")
OUTER_ATTR_START = re.compile(r"#\s*\[")
STRUCT_DECL = re.compile(r"(?:pub(?:\s*\([^)]*\))?\s+)?struct\s+([A-Za-z_][A-Za-z0-9_]*)\b")
STRUCT_FIELD_DECL = re.compile(r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:r#)?([A-Za-z_][A-Za-z0-9_]*)\s*:\s*([\s\S]+)")
SENSITIVE_FIELD_NAME = re.compile(
    r"(?:^|_)(?:endpoint_url|api_key|resumption_handle|secret|password|auth_token|access_token|bearer_token)$"
)
PRESENCE_FLAG_TYPES = frozenset({"bool", "Option<bool>", "std::option::Option<bool>", "core::option::Option<bool>"})


def _attr_derives_debug(code: str, start: int, end: int) -> bool:
    attr = DERIVE_ATTR.match(code, start, end)
    if attr is None:
        return False
    close = closing_delimiter_index(code, attr.end() - 1)
    if close is None or close >= end:
        return False

    items = comma_separated_items(code, attr.end(), close)
    if attr.group(1) == "cfg_attr":
        condition_start, condition_end = next(items)
        if code[condition_start:condition_end].strip() == "test":
            return False
        return any(_attr_derives_debug(code, item_start, item_end) for item_start, item_end in items)

    for item_start, item_end in items:
        trait = re.sub(r"\s+", "", code[item_start:item_end])
        if trait == "Debug" or trait.endswith("::Debug"):
            return True
    return False


def _skip_ws_and_outer_attrs(code: str, pos: int, limit: int | None = None) -> int | None:
    end_limit = len(code) if limit is None else limit
    while pos < end_limit:
        while pos < end_limit and code[pos].isspace():
            pos += 1
        if pos >= end_limit:
            return pos
        attr = OUTER_ATTR_START.match(code, pos, end_limit)
        if attr is None:
            return pos
        close = closing_delimiter_index(code, attr.end() - 1)
        if close is None or close >= end_limit:
            return None
        pos = close + 1
    return pos


def _struct_body_bounds(code: str, after_name: int) -> tuple[int, int] | None:
    n = len(code)
    pos = after_name
    while pos < n and code[pos].isspace():
        pos += 1
    if pos < n and code[pos] == "<":
        gen_end = closing_generic_index(code, pos)
        if gen_end is None:
            return None
        pos = gen_end + 1
        while pos < n and code[pos].isspace():
            pos += 1
    if re.match(r"where\b", code[pos:]):
        pos += len("where")
        while pos < n:
            ch = code[pos]
            if ch == "{":
                break
            if ch in ";}":
                return None
            if ch in "([":
                end = closing_delimiter_index(code, pos)
                if end is None:
                    return None
                pos = end + 1
            elif ch == "<":
                end = closing_generic_index(code, pos)
                if end is None:
                    return None
                pos = end + 1
            else:
                pos += 1
    if pos >= n or code[pos] != "{":
        return None
    body_end = closing_delimiter_index(code, pos)
    if body_end is None:
        return None
    return pos, body_end


def check_secret_debug_redaction(root: Path, errors: list[str]) -> None:
    for rel, text, code in swift_sources(root):
        check_swift_redaction(rel, code, errors)
        check_swift_defaults(rel, text, code, errors)

    for rs_file in sorted(root.glob("crates/*/src/**/*.rs")):
        rel = rs_file.relative_to(root).as_posix()
        prod_code = strip_comments_and_strings(split_prod_and_test_code(rs_file.read_text(encoding="utf-8"))[0])
        for attr in OUTER_ATTR_START.finditer(prod_code):
            attr_end = closing_delimiter_index(prod_code, attr.end() - 1)
            if attr_end is None or not _attr_derives_debug(prod_code, attr.end(), attr_end):
                continue
            struct_pos = _skip_ws_and_outer_attrs(prod_code, attr_end + 1)
            if struct_pos is None:
                continue
            struct_match = STRUCT_DECL.match(prod_code, struct_pos)
            if struct_match is None:
                continue
            bounds = _struct_body_bounds(prod_code, struct_match.end())
            if bounds is None:
                continue
            struct_name = struct_match.group(1)
            body_start, body_end = bounds
            line = prod_code.count("\n", 0, attr.start()) + 1
            for field_start, field_end in comma_separated_items(prod_code, body_start + 1, body_end):
                cursor = _skip_ws_and_outer_attrs(prod_code, field_start, field_end)
                if cursor is None or cursor >= field_end:
                    continue
                field_text = prod_code[cursor:field_end].strip()
                if not field_text:
                    continue
                field_match = STRUCT_FIELD_DECL.match(field_text)
                if field_match is None:
                    continue
                field_name = field_match.group(1)
                if not SENSITIVE_FIELD_NAME.search(field_name):
                    continue
                field_type = re.sub(r"\s+", "", field_match.group(2))
                if field_type in PRESENCE_FLAG_TYPES:
                    continue
                errors.append(
                    f"{rel}:{line}: struct `{struct_name}` holds sensitive field `{field_name}` and must not "
                    "`#[derive(Debug)]`; implement a manual `fmt::Debug` that redacts it "
                    "(e.g. `<redacted>` or `<configured>`), matching `SessionConfig` and `FfiSessionConfig`."
                )


MAC_CORE = "apps/macos/Sources/SonloMacCore"
ALLOWED_SWIFT_UNCHECKED_SENDABLE = {
    (f"{MAC_CORE}/Model/SettingsStore.swift", "@unchecked Sendable"): LegacySuppression(
        1,
        "UserDefaults is documented thread-safe by Apple but not yet Sendable in the macOS SDK.",
        LEGACY_SUPPRESSION_EXPIRY,
    ),
    (f"{MAC_CORE}/Engine/EngineProcessClient.swift", "@unchecked Sendable"): LegacySuppression(
        1, "ProcessEngineSessionHandle serializes all mutable state on its private ioQueue.", LEGACY_SUPPRESSION_EXPIRY
    ),
    (f"{MAC_CORE}/Services/CarbonHotkeyController.swift", "@unchecked Sendable"): LegacySuppression(
        1,
        "CarbonHotkeyController keeps mutable state on MainActor while cleaning up C handles in nonisolated deinit.",
        LEGACY_SUPPRESSION_EXPIRY,
    ),
}


def strip_swift_comments_and_strings(text: str, *, keep_strings: bool = False) -> str:
    """Preserve offsets and executable interpolation expressions, including nested literals."""
    code = list(text)
    token = re.compile(r'//[^\n]*|/\*|[()]|(#*)("""|")')

    def mask(start: int, end: int) -> None:
        code[start:end] = mask_source(text[start:end])

    def scan(pos: int, depth: int = 0) -> int:
        while match := token.search(text, pos):
            pos = match.end()
            if match[0] in ("(", ")"):
                if depth:
                    depth += 1 if match[0] == "(" else -1
                    if not depth:
                        return pos
            elif match[0].startswith("//"):
                mask(match.start(), pos)
            elif match[0] == "/*":
                level = 1
                for marker in RUST_BLOCK_COMMENT_MARKER.finditer(text, pos):
                    level += 1 if marker[0] == "/*" else -1
                    if not level:
                        pos = marker.end()
                        break
                else:
                    pos = len(text)
                mask(match.start(), pos)
            else:
                start = match.start()
                escape = "\\" + match[1]
                end = match[2] + match[1]
                while pos < len(text):
                    if text.startswith(end, pos):
                        pos += len(end)
                        break
                    if text.startswith(escape, pos):
                        pos += len(escape)
                        if text.startswith("(", pos):
                            if not keep_strings:
                                mask(start, pos)
                            pos = scan(pos + 1, 1)
                            start = pos
                        else:
                            pos += 1
                    else:
                        pos += 1
                if not keep_strings:
                    mask(start, pos)
        return len(text)

    scan(0)
    return "".join(code)


def swift_sources(root: Path) -> Iterator[tuple[str, str, str]]:
    for path in sorted(root.glob("apps/macos/Sources/**/*.swift")):
        text = path.read_text(encoding="utf-8")
        yield path.relative_to(root).as_posix(), text, strip_swift_comments_and_strings(text)


def check_macos_concurrency(root: Path, errors: list[str]) -> None:
    observed: Counter[tuple[str, str]] = Counter()
    patterns = {
        "@unchecked Sendable": r"@\s*unchecked\s+Sendable\b",
        "nonisolated(unsafe)": r"\bnonisolated\s*\(\s*unsafe\s*\)",
    }
    for rel, _, code in swift_sources(root):
        for spelling, pattern in patterns.items():
            key = (rel, spelling)
            entry = ALLOWED_SWIFT_UNCHECKED_SENDABLE.get(key)
            for match in re.finditer(pattern, code):
                observed[key] += 1
                if entry is None or observed[key] > entry.max_count:
                    line = code.count("\n", 0, match.start()) + 1
                    errors.append(
                        f"{rel}:{line}: {spelling} exceeds ALLOWED_SWIFT_UNCHECKED_SENDABLE in scripts/check-architecture.py. "
                        "Use @MainActor isolation, an immutable Sendable value type, or an actor."
                    )
    for key, entry in ALLOWED_SWIFT_UNCHECKED_SENDABLE.items():
        rel, spelling = key
        if date.today() > entry.expires:
            errors.append(
                f"{rel}: {spelling} expired on {entry.expires} ({entry.reason}). Remove the expired exemption."
            )
        if root == ROOT and observed[key] < entry.max_count:
            errors.append(
                f"{rel}: stale ALLOWED_SWIFT_UNCHECKED_SENDABLE entry for {spelling}. Reduce max_count to {observed[key]} or remove the entry."
            )


SWIFT_SECRET = re.compile(
    r"api_?key|secret|password|(?:auth|access|bearer)_?token|resumption_?handle|endpoint_?url", re.I
)


def delimited_bodies(code: str, pattern: str) -> Iterator[tuple[re.Match[str], str]]:
    """The pattern consumes the opening delimiter in masked source."""
    for match in re.finditer(pattern, code):
        end = closing_delimiter_index(code, match.end() - 1)
        if end is not None:
            yield match, code[match.end() : end]


def swift_members(body: str) -> str:
    """Exclude nested types, method locals and computed property bodies."""
    parts = []
    pos = 0
    while (start := body.find("{", pos)) >= 0:
        end = closing_delimiter_index(body, start)
        if end is None:
            break
        parts.extend((body[pos : start + 1], mask_source(body[start + 1 : end])))
        pos = end
    return "".join(parts) + body[pos:]


def swift_sensitive_fields(members: str) -> Iterator[str]:
    for prop in re.finditer(r"\b(?:let|var)\s+(\w+)\s*([:=])", members):
        if not SWIFT_SECRET.search(prop[1]):
            continue
        if prop[2] == ":" and re.match(
            r"\s*(?:Bool\b|\([^)]*\)\s*->|[^={;\n}]*\{(?!\s*(?:willSet|didSet)\b))", members[prop.end() :]
        ):
            continue
        yield prop[1]
    for case, args in delimited_bodies(members, r"\bcase\s+(\w+)\s*\("):
        if SWIFT_SECRET.search(case[1]) and not re.fullmatch(r"\s*Bool\??\s*", args):
            yield case[1]
        for field in re.finditer(r"\b(\w+)\s*:(?!\s*Bool\b)", args):
            if SWIFT_SECRET.search(field[1]):
                yield field[1]


def check_swift_redaction(rel: str, code: str, errors: list[str]) -> None:
    declarations = list(delimited_bodies(code, r"\b(struct|class|actor|enum|extension)\s+(\w+)\b([^{}]*)\{"))
    for decl, body in declarations:
        fields = set(swift_sensitive_fields(swift_members(body)))
        if not fields:
            continue
        protocols = set()
        descriptions = {}
        for other, contents in declarations:
            if other[2] != decl[2] or (other != decl and other[1] != "extension"):
                continue
            protocols.update(re.findall(r"\bCustom(?:Debug)?StringConvertible\b", other[3]))
            for prop in re.finditer(
                r"\bvar\s+(debugDescription|description)\s*:\s*String\s*\{", swift_members(contents)
            ):
                end = closing_delimiter_index(contents, prop.end() - 1)
                descriptions[prop[1]] = contents[prop.end() : end]
        valid = ("CustomDebugStringConvertible" in protocols and "debugDescription" in descriptions) or (
            "CustomStringConvertible" in protocols and "description" in descriptions
        )
        for field in sorted(fields):
            if not valid or any(re.search(rf"\b{field}\b", value) for value in descriptions.values()):
                errors.append(
                    f"{rel}: {decl[2]} holds {field}. Implement redacting CustomDebugStringConvertible "
                    "without interpolating the field, as in EngineSessionConfiguration, EngineCommand, "
                    "StartCommandPayload and SettingsTransientState."
                )


def check_swift_defaults(rel: str, text: str, code: str, errors: list[str]) -> None:
    if (
        "UserDefaults" not in code
        and not re.search(r"\b(?:userDefaults|defaults)\b", code)
        and not rel.endswith("/SettingsStore.swift")
    ):
        return
    literals = strip_swift_comments_and_strings(text, keep_strings=True)
    receivers = {"UserDefaults", "userDefaults", "defaults"}
    receivers.update(re.findall(r"\b(\w+)\s*(?::\s*|=\s*)UserDefaults\b", code))
    receiver = r"\b(?:" + "|".join(sorted(receivers)) + r")(?:\s*\.\s*standard|\s*\([^()]*\)\??)?"
    spans = [(m.start(), m.end() + len(args)) for m, args in delimited_bodies(code, receiver + r"\s*\.\s*\w+\s*\(")]
    for key in re.finditer(r"\bstatic\s+(?:let|var)\s+\w+[^=\n]*=", code):
        spans.append((key.start(), literals.find("\n", key.end()) if "\n" in literals[key.end() :] else len(code)))
    for start, end in spans:
        if SWIFT_SECRET.search(literals[start:end]):
            line = code.count("\n", 0, start) + 1
            errors.append(
                f"{rel}:{line}: Keep secrets out of UserDefaults. Use SystemKeychainStore in "
                f"{MAC_CORE}/Services/KeychainStore.swift."
            )


def first_delimited_body(source: str, pattern: str) -> str:
    return next((body for _, body in delimited_bodies(source, pattern)), "")


def check_macos_contracts(root: Path, errors: list[str]) -> None:
    rust_languages = "crates/sonlo-core/src/languages.rs"
    swift_languages = f"{MAC_CORE}/Model/LanguageCatalog.swift"
    rust_pipeline = "crates/sonlo-ai/src/protocol.rs"
    swift_model = f"{MAC_CORE}/Model/TranslationModel.swift"

    def source(rel: str) -> str:
        path = root / rel
        if not path.is_file():
            return ""
        text = path.read_text(encoding="utf-8")
        if rel.endswith(".rs"):
            return strip_comments_and_strings(text, keep_strings=True)
        return strip_swift_comments_and_strings(text, keep_strings=True)

    languages = first_delimited_body(source(rust_languages), r"\bconst\s+SUPPORTED_LANGUAGES\b[^=]*=\s*&\s*\[")
    catalog = first_delimited_body(source(swift_languages), r"\benum\s+LanguageCatalog\s*\{")
    all_languages = first_delimited_body(catalog, r"\blet\s+all\b[^=]*=\s*\[")
    quick = first_delimited_body(catalog, r"\blet\s+quickMenuCodes\b[^=]*=\s*\[")
    canonical = re.findall(r'\(\s*"([^"]+)"\s*,\s*"([^"]+)"\s*\)', languages)
    actual = re.findall(r'\bcode\s*:\s*"([^"]+)"\s*,\s*englishName\s*:\s*"([^"]+)"', all_languages)
    menu = re.findall(r'"([^"]*)"', quick)
    expected_codes, codes = dict(canonical), dict(actual)
    label = f"{swift_languages} (LanguageCatalog.all) must match {rust_languages} (SUPPORTED_LANGUAGES)"
    if not canonical or not actual or len(expected_codes) != len(canonical) or len(codes) != len(actual):
        errors.append(f"{label}. Restore nonempty catalogs with unique language codes.")
    if canonical and actual and expected_codes != codes:
        errors.append(
            f"{label}. Restore {sorted(set(canonical) - set(actual))}, remove {sorted(set(actual) - set(canonical))}."
        )
    unknown = set(menu) - codes.keys()
    duplicates = sorted(code for code, count in Counter(menu).items() if count > 1)
    if not quick or unknown or duplicates:
        errors.append(
            f"{label}. Restore quickMenuCodes with unique catalog codes. Unknown {sorted(unknown)}, duplicates {duplicates}."
        )

    pipeline = first_delimited_body(source(rust_pipeline), r"\bimpl\s+TranslationPipeline\s*\{")
    wire = first_delimited_body(pipeline, r"\bfn\s+as_str\b[^{]*\{")
    model = first_delimited_body(source(swift_model), r"\benum\s+TranslationModel\b[^{]*\{")
    expected = set(re.findall(r'\bSelf::\w+\s*=>\s*"([^"]+)"', wire))
    values = set(re.findall(r'\bcase\s+\w+\s*=\s*"([^"]+)"', model))
    if not expected or expected != values:
        errors.append(
            f"{swift_model} (TranslationModel) must match {rust_pipeline} (TranslationPipeline::as_str). "
            f"Set raw values to {sorted(expected)}, found {sorted(values)}."
        )


def check_macos_packaging(root: Path, errors: list[str]) -> None:
    build = root / "apps/macos/build.sh"
    script = build.read_text(encoding="utf-8") if build.is_file() else ""
    script = re.sub(r"(?m)^[ \t]*#.*$", "", script)
    for safeguard in (
        "mktemp -d",
        "cp -X",
        "ditto --noextattr --norsrc",
        "device-manifest.json",
        "codesign --force --sign -",
        "codesign --verify --deep --strict",
        "smoke_check_bundle",
    ):
        if safeguard not in script:
            errors.append(f"apps/macos/build.sh: restore missing packaging safeguard '{safeguard}'.")

    plist_path = root / "apps/macos/Info.plist"
    try:
        info = plistlib.loads(plist_path.read_bytes())
    except (OSError, plistlib.InvalidFileException, ValueError, ExpatError):
        errors.append("apps/macos/Info.plist: restore a valid property list for silent launch.")
        return
    if not isinstance(info, dict) or info.get("LSUIElement") is not True:
        errors.append("apps/macos/Info.plist: set LSUIElement to true for silent launch.")
    usage = info.get("NSMicrophoneUsageDescription") if isinstance(info, dict) else None
    if not isinstance(usage, str) or not usage.strip():
        errors.append("apps/macos/Info.plist: supply a nonempty NSMicrophoneUsageDescription string.")


def check_menu_callbacks(rel: str, code: str, errors: list[str]) -> None:
    callbacks = r"\bfunc\s+(menuWillOpen|menuDidClose)\s*\([^)]*\)[^{]*\{"
    deferred = r"\b(?:Task|DispatchQueue\s*\.\s*main\s*\.\s*async)\s*\{"
    for callback, body in delimited_bodies(code, callbacks):
        for closure, contents in delimited_bodies(body, deferred):
            end = closure.end() + len(contents)
            body = body[: closure.start()] + mask_source(body[closure.start() : end]) + body[end:]
        if call := re.search(r"\b(rebuildMenu|removeAllItems|addItem|insertItem)\s*\(", body):
            errors.append(
                f"{rel}: {callback[1]} calls {call[1]} synchronously. Move structural changes to "
                "menuNeedsUpdate(_:) or a deferred Task { @MainActor ... }."
            )


def check_macos_safety(root: Path, errors: list[str]) -> None:
    check_macos_packaging(root, errors)
    helper = f"{MAC_CORE}/Engine/EngineProcessClient.swift"
    bundled = False
    for rel, text, code in swift_sources(root):
        if rel == helper:
            default = first_delimited_body(code, r"\bfunc\s+defaultExecutableURL\s*\([^)]*\)[^{]*\{")
            bundled = bool(re.search(r"\bBundle\s*\.\s*main\s*\.\s*executableURL\b", default))
            forbidden = re.findall(
                r"\b(?:ProcessInfo\s*\.\s*processInfo\s*\.\s*environment|CommandLine\s*\.\s*arguments)\b", code
            )
            if '"SONLO_ENGINE_PATH"' in strip_swift_comments_and_strings(text, keep_strings=True):
                forbidden.append("SONLO_ENGINE_PATH")
            if forbidden:
                errors.append(
                    f"{rel}: remove {', '.join(forbidden)}. Resolve the helper via ProcessEngineClient.bundledExecutableURL."
                )
        if prompt := re.search(r"\b(CGRequestListenEventAccess|AXIsProcessTrustedWithOptions)\b", code):
            errors.append(
                f"{rel}: replace {prompt[1]} with SystemModifierMonitoringPermissionProvider.isAuthorized() "
                "(silent AXIsProcessTrusted() || CGPreflightListenEventAccess()) and openSystemSettings()."
            )
        check_menu_callbacks(rel, code, errors)
        legacy = re.findall(
            r"\bObservableObject\b|@\s*(?:Published|StateObject|ObservedObject)\b|\.\s*(?:foregroundColor|cornerRadius)(?=\s*\()",
            code,
        )
        if legacy:
            errors.append(
                f"{rel}: replace {', '.join(sorted(set(legacy)))} with @Observable, .foregroundStyle(...) "
                "and .clipShape(.rect(cornerRadius: ...))."
            )
    if not bundled:
        errors.append(
            f"{helper}: pass Bundle.main.executableURL to ProcessEngineClient.bundledExecutableURL inside defaultExecutableURL."
        )


def main() -> int:
    checks = {
        "macos_safety": check_macos_safety,
        "macos_contracts": check_macos_contracts,
        "macos_concurrency": check_macos_concurrency,
        "metadata": check_cargo_metadata,
        "traits": check_traits_and_nongoals,
        "suppressions": check_prod_lint_suppressions,
        "rt_callbacks": check_rt_audio_callbacks,
        "cpal_host": check_cpal_host_isolation,
        "portability": check_windows_portability,
        "secrets": check_secret_debug_redaction,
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
