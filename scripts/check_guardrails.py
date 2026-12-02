"""Check structural and comment-marker guardrails across crates/ and scripts/.

From the repository root:
    python scripts/check_guardrails.py
    python -m unittest discover -s scripts -p test_check_guardrails.py

Checks:
1. Generic module/file names (`util`, `utils`, `helper`, `helpers`, `common`)
   are forbidden under `crates/*/src/`. (Rust integration-test helpers under
   `crates/*/tests/common/` are intentionally allowed.)
2. Forbidden pending-task/excuse markers (defined in `CASE_SENSITIVE_MARKERS`
   and `CASE_INSENSITIVE_MARKERS`) must not remain in `crates/` or `scripts/`.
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
    r"\b(" + "|".join(re.escape(m) for m in CASE_SENSITIVE_MARKERS) + r")\b"
)
CASE_INSENSITIVE_RE = re.compile(
    r"\b(" + "|".join(re.escape(m) for m in CASE_INSENSITIVE_MARKERS) + r")\b",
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
