"""Check structural, lint-suppression, and marker guardrails across crates/ and scripts/.

From the repository root:
    python scripts/check_guardrails.py
    python -m unittest discover -s scripts -p test_check_guardrails.py

Checks:
1. Generic module/file names (`util`, `utils`, `helper`, `helpers`, `common`)
   are forbidden under `crates/*/src/`. (Rust integration-test helpers under
   `crates/*/tests/common/` are intentionally allowed.)
2. Forbidden pending-task/excuse markers (defined in `CASE_SENSITIVE_MARKERS`
   and `CASE_INSENSITIVE_MARKERS`) must not remain in `crates/` or `scripts/`.
   ASCII identifier boundaries are used so Japanese-adjacent markers are caught.
3. Production Rust files under `crates/*/src/` (excluding test modules/files)
   must not use inner `#![allow(...)]` or non-test `#![cfg_attr(..., allow(...))]`
   attributes, and must not suppress critical panic/float/slice lints
   (`unwrap_used`, `expect_used`, `panic`, `unreachable`, `todo`, `unimplemented`,
   `float_arithmetic`, `string_slice`).
4. Under Worker src/, only wiring.rs may reference the persistence crate, and
   wiring.rs may not re-export imports or expose type aliases.
"""

from pathlib import Path, PurePosixPath
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]

FORBIDDEN_GENERIC_NAMES = frozenset({
    "util",
    "utils",
    "helper",
    "helpers",
    "common",
})

FORBIDDEN_PRODUCTION_SUPPRESSIONS = frozenset({
    "unwrap_used",
    "expect_used",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "float_arithmetic",
    "string_slice",
})

# Split literals so this script itself can be scanned without exemptions.
CASE_SENSITIVE_MARKERS = (
    "TO" + "DO",
    "FIX" + "ME",
    "X" + "XX",
    "HA" + "CK",
)
CASE_INSENSITIVE_MARKERS = (
    "work" + "around",
)

CASE_SENSITIVE_RE = re.compile(
    r"(?<![A-Za-z0-9_])("
    + "|".join(re.escape(m) for m in CASE_SENSITIVE_MARKERS)
    + r")(?![A-Za-z0-9_])"
)
CASE_INSENSITIVE_RE = re.compile(
    r"(?<![A-Za-z0-9_])("
    + "|".join(re.escape(m) for m in CASE_INSENSITIVE_MARKERS)
    + r")(?![A-Za-z0-9_])",
    re.IGNORECASE,
)

SCANNED_SUFFIXES = frozenset({
    ".rs",
    ".py",
    ".mjs",
    ".js",
    ".ts",
    ".tsx",
    ".toml",
    ".sql",
    ".json",
})
SKIPPED_DIRS = frozenset({
    "__pycache__",
    "node_modules",
    "target",
    ".git",
    ".wrangler",
})


def is_production_rust_source(path_str):
    """Return True for non-test Rust files under crates/*/src/."""
    posix = PurePosixPath(str(path_str).replace("\\", "/"))
    parts = posix.parts
    if len(parts) < 4 or parts[0] != "crates" or parts[2] != "src":
        return False
    if posix.suffix.lower() != ".rs":
        return False
    inner = parts[3:]
    if any(part == "tests" for part in inner[:-1]):
        return False
    name = inner[-1]
    if name == "tests.rs" or name.endswith("_tests.rs"):
        return False
    return True


def generic_name_violations(paths):
    """Yield (posix_path, offending_segment) for forbidden generic names under crates/*/src/."""
    for raw in paths:
        posix = PurePosixPath(str(raw).replace("\\", "/"))
        parts = posix.parts
        if len(parts) < 4 or parts[0] != "crates" or parts[2] != "src":
            continue
        inner = parts[3:]
        for directory in inner[:-1]:
            if directory.lower() in FORBIDDEN_GENERIC_NAMES:
                yield posix.as_posix(), directory
                break
        else:
            stem = PurePosixPath(inner[-1]).stem.lower()
            if stem in FORBIDDEN_GENERIC_NAMES:
                yield posix.as_posix(), inner[-1]


def marker_violations(path_str, text):
    """Yield (path_str, line_number, matched_marker) for forbidden markers in text."""
    for lineno, line in enumerate(text.splitlines(), 1):
        match = CASE_SENSITIVE_RE.search(line) or CASE_INSENSITIVE_RE.search(line)
        if match:
            yield path_str, lineno, match.group(1)


def _skip_rust_trivia(text, i):
    """If text[i:] starts a Rust comment or string/char literal, return index after it; else None."""
    n = len(text)
    if text.startswith("//", i):
        nl = text.find("\n", i)
        return n if nl == -1 else nl + 1
    if text.startswith("/*", i):
        depth = 1
        j = i + 2
        while j < n and depth > 0:
            if text.startswith("/*", j):
                depth += 1
                j += 2
            elif text.startswith("*/", j):
                depth -= 1
                j += 2
            else:
                j += 1
        return j
    # Raw strings: r"...", r#"..."#, br"...", br#"..."#
    if text[i] in ("r", "b"):
        j = i + 1 if text[i] == "r" else (i + 2 if text.startswith("br", i) else -1)
        if j != -1:
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                end_delim = '"' + ("#" * hashes)
                end = text.find(end_delim, j + 1)
                return n if end == -1 else end + len(end_delim)
    # Normal or byte strings
    if text[i] == '"' or text.startswith('b"', i):
        j = i + (2 if text[i] == "b" else 1)
        while j < n:
            if text[j] == "\\":
                j += 2
            elif text[j] == '"':
                return j + 1
            else:
                j += 1
        return n
    # Char literals (avoid confusing with Rust lifetimes like 'a or 'static)
    if text[i] == "'":
        if i + 2 < n and text[i + 1] == "\\":
            j = i + 3
            while j < n and text[j] != "'" and text[j] != "\n":
                j += 1
            if j < n and text[j] == "'":
                return j + 1
        elif i + 2 < n and text[i + 2] == "'" and text[i + 1] != "\n":
            return i + 3
    return None


def _read_balanced(text, start, open_ch, close_ch):
    """Starting at open_ch, return (inner_text, index_after_close_ch)."""
    n = len(text)
    depth = 1
    i = start + 1
    while i < n and depth > 0:
        skipped = _skip_rust_trivia(text, i)
        if skipped is not None:
            i = skipped
            continue
        ch = text[i]
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return text[start + 1 : i], i + 1
        i += 1
    return text[start + 1 :], n


def _strip_comments_and_strings(text):
    """Replace comments and string literals with spaces to safely inspect attribute syntax."""
    out = []
    i = 0
    n = len(text)
    while i < n:
        skipped = _skip_rust_trivia(text, i)
        if skipped is not None:
            out.append(" " + "\n" * text.count("\n", i, skipped))
            i = skipped
        else:
            out.append(text[i])
            i += 1
    return "".join(out)


def _split_top_level(text):
    """Split text by top-level commas (outside parentheses/brackets)."""
    parts = []
    depth = 0
    start = 0
    for idx, ch in enumerate(text):
        if ch in "([":
            depth += 1
        elif ch in ")]":
            depth = max(0, depth - 1)
        elif ch == "," and depth == 0:
            parts.append(text[start:idx].strip())
            start = idx + 1
    tail = text[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def _parse_call(expr):
    """If expr is `name(args)`, return (normalized_name, args); else (normalized_expr, None)."""
    expr = expr.strip()
    open_idx = expr.find("(")
    if open_idx == -1 or not expr.endswith(")"):
        return re.sub(r"\s+", "", expr), None
    name = re.sub(r"\s+", "", expr[:open_idx])
    return name, expr[open_idx + 1 : -1].strip()


def _extract_attr_effects(expr):
    """Return (has_non_test_allow, suppressed_lints) for an attribute expression.

    Recursively inspects nested `cfg_attr(...)` while skipping test-only
    `cfg_attr(test, ...)`.
    """
    name, args = _parse_call(expr)
    if name in ("allow", "expect") and args is not None:
        return (name == "allow"), _lint_names_from_args(args)
    if name == "cfg_attr" and args is not None:
        items = _split_top_level(args)
        if len(items) < 2:
            return False, []
        cond = re.sub(r"\s+", "", items[0])
        if cond == "test":
            return False, []
        has_allow = False
        lints = []
        for sub in items[1:]:
            sub_allow, sub_lints = _extract_attr_effects(sub)
            has_allow = has_allow or sub_allow
            lints.extend(sub_lints)
        return has_allow, lints
    return False, []


def _extract_suppressed_lints(attr_body):
    """Return (has_non_test_allow, suppressed_lints) for an attribute body."""
    cleaned = _strip_comments_and_strings(attr_body).strip()
    return _extract_attr_effects(cleaned)


def _lint_names_from_args(args):
    lints = []
    for item in _split_top_level(args):
        if "=" in item:
            continue
        norm = re.sub(r"\s+", "", item)
        if norm.startswith("clippy::"):
            norm = norm[len("clippy::") :]
        if norm:
            lints.append(norm)
    return lints


def _skip_cfg_test_item(text, i):
    """Skip the item immediately following `#[cfg(test)]` (e.g., `mod tests { ... }`)."""
    n = len(text)
    while i < n:
        skipped = _skip_rust_trivia(text, i)
        if skipped is not None:
            i = skipped
            continue
        if text.startswith("#[", i):
            _, i = _read_balanced(text, i + 1, "[", "]")
            continue
        if text[i] == "{":
            _, i = _read_balanced(text, i, "{", "}")
            return i
        if text[i] == ";":
            return i + 1
        i += 1
    return n


def production_attribute_violations(path_str, text):
    """Yield (path_str, line_number, message) for forbidden lint suppressions in production Rust."""
    if not is_production_rust_source(path_str):
        return

    n = len(text)
    i = 0
    while i < n:
        skipped = _skip_rust_trivia(text, i)
        if skipped is not None:
            i = skipped
            continue
        if text.startswith("#![", i) or text.startswith("#[", i):
            is_inner = text.startswith("#![", i)
            lineno = text.count("\n", 0, i) + 1
            bracket_pos = i + (2 if is_inner else 1)
            body, next_i = _read_balanced(text, bracket_pos, "[", "]")
            cleaned = _strip_comments_and_strings(body).strip()

            if not is_inner and re.fullmatch(r"cfg\s*\(\s*test\s*\)", cleaned):
                i = _skip_cfg_test_item(text, next_i)
                continue

            has_non_test_allow, lints = _extract_suppressed_lints(body)
            if is_inner and has_non_test_allow:
                yield (
                    path_str,
                    lineno,
                    "forbidden inner #![allow(...)] in production code",
                )
            for lint in lints:
                if lint in FORBIDDEN_PRODUCTION_SUPPRESSIONS:
                    yield (
                        path_str,
                        lineno,
                        f"forbidden suppression of '{lint}' in production code",
                    )
            i = next_i
            continue
        i += 1



WORKER_WIRING = PurePosixPath("crates/worker/src/wiring.rs")
PERSISTENCE_CRATE = re.compile(r"\broomshare_persistence\b")


# Name resolution is unnecessary: wiring exposes constructors and traits, not imports or aliases.
WIRING_REEXPORT = re.compile(
    r"(?<![\w#])pub(?:\s+|\s*\((?!\s*self\s*\))[^()]*\)\s*)"
    r"(?:use|extern\s+crate|type)\b"
)


def worker_persistence_violations(path_str, text):
    """Yield references outside wiring or visible re-exports inside wiring."""
    path = PurePosixPath(str(path_str).replace("\\", "/"))
    if path.parts[:3] != WORKER_WIRING.parts[:3]:
        return
    source = _strip_comments_and_strings(text)
    if path == WORKER_WIRING:
        for item in WIRING_REEXPORT.finditer(source):
            yield (
                path.as_posix(),
                source.count("\n", 0, item.start()) + 1,
                "wiring.rs must not re-export imports or expose type aliases",
            )
        return
    for lineno, line in enumerate(source.splitlines(), 1):
        if PERSISTENCE_CRATE.search(line):
            yield (
                path.as_posix(),
                lineno,
                "roomshare_persistence is only allowed in crates/worker/src/wiring.rs",
            )


def iter_repo_files(root):
    """Yield relative POSIX paths and full Path objects under crates/ and scripts/."""
    if (root / ".git").exists():
        output = subprocess.check_output(
            [
                "git",
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
                "crates",
                "scripts",
            ],
            cwd=root,
        )
        for raw in sorted(output.decode("utf-8").split("\0")):
            if not raw:
                continue
            path = root / raw
            if not path.is_file():
                continue
            posix = PurePosixPath(raw.replace("\\", "/"))
            if any(part in SKIPPED_DIRS for part in posix.parts):
                continue
            yield posix.as_posix(), path
        return

    for top in ("crates", "scripts"):
        base = root / top
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*")):
            if not path.is_file():
                continue
            rel = path.relative_to(root)
            if any(part in SKIPPED_DIRS for part in rel.parts):
                continue
            yield rel.as_posix(), path


def check_repository(root=ROOT):
    """Return a list of error strings for the repository at `root`."""
    errors = []
    files = list(iter_repo_files(root))

    for rel_path, segment in generic_name_violations(rel for rel, _ in files):
        errors.append(
            f"{rel_path}: forbidden generic module/file name '{segment}' under crates/*/src/"
        )

    for rel_path, full_path in files:
        if full_path.suffix.lower() not in SCANNED_SUFFIXES:
            continue
        try:
            text = full_path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        for path_str, lineno, marker in marker_violations(rel_path, text):
            errors.append(f"{path_str}:{lineno}: forbidden marker '{marker}'")
        if full_path.suffix.lower() == ".rs":
            for path_str, lineno, msg in production_attribute_violations(rel_path, text):
                errors.append(f"{path_str}:{lineno}: {msg}")
            for path_str, lineno, msg in worker_persistence_violations(rel_path, text):
                errors.append(f"{path_str}:{lineno}: {msg}")

    return errors


def main():
    errors = check_repository(ROOT)
    for err in errors:
        print(f"error: {err}")
    if errors:
        return 1
    print("Guardrails check passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
