"""Check repository documentation with Python 3.12 and Git.

From the repository root:
    python scripts/check_docs.py links
    python scripts/check_docs.py retired
    python scripts/check_docs.py all
    python scripts/check_docs.py append --base origin/main
    python scripts/check_docs.py moves --base origin/main
    python -m unittest discover -s scripts -p test_check_docs.py

Set DOCS_PR_BODY to the Markdown PR body for moves (or all with --base).
Links and retired inspect the working copies of tracked files. PR checks
compare the merge base to the checked-out HEAD and read destinations at HEAD.
"""

import argparse
from dataclasses import dataclass
import html
import os
from pathlib import Path, PurePosixPath
import posixpath
import re
import subprocess
import unicodedata
from urllib.parse import unquote, urlsplit


ROOT = Path(__file__).resolve().parents[1]
GUIDE = "docs/文書の書き方と検証.md"
SPECS = "docs/specs/"
DESIGNS = "docs/implementation/"
PR_BODY = "PR本文"

FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})(.*)$")
HEADING = re.compile(r"^ {0,3}(#{1,6})(?=[ \t]|$)[ \t]*(.*?)\s*$")
SETEXT = re.compile(r"^ {0,3}(?:=+|-+)[ \t]*$")
INLINE_CODE = re.compile(r"(?<!`)(`+)(?!`)(.+?)(?<!`)\1(?!`)")
UNDERSCORE_EMPHASIS = re.compile(r"(?<![\w\\])(_+)(?=\S)(.+?)(?<=\S)\1(?!\w)")
ESCAPED_PUNCTUATION = re.compile(r"""\\([!"#$%&'()*+,\-./:;<=>?@\[\]\\^_`{|}~])""")
DESTINATION = r"(?P<destination><[^<>\n]*>|(?:\\.|[^\s()\\]|\((?:\\.|[^()\s\\])*\))*)"
TITLE = r"""(?:[ \t]+(?:"[^"]*"|'[^']*'|\([^()]*\)))?"""
INLINE_LINK = re.compile(
    r"(?<!\\)\[(?P<label>(?:\\.|[^\[\]\\]|\[[^\[\]]*\])*)\]\([ \t]*"
    + DESTINATION + TITLE + r"[ \t]*\)"
)
LINK_REFERENCE = re.compile(r"^ {0,3}\[(?!\^)[^\]]+\]:[ \t]*" + DESTINATION + TITLE + r"[ \t]*$")
APPEND_MARKER = re.compile(r"今回の追加|[0-9]{4}-[0-9]{2}-[0-9]{2}(?:改訂|追記)")
MOVE_HEADER = ("区分", "旧の記述（要約）", "行き先", "検索語")


@dataclass(frozen=True)
class Diagnostic:
    file: str
    line: int
    reason: str

    def print(self):
        file = self.file.replace("\r", r"\r").replace("\n", r"\n")
        print(f"error: {file}:{self.line}: {self.reason}")
        if os.environ.get("GITHUB_ACTIONS") == "true":
            file = escape_annotation(self.file).replace(":", "%3A").replace(",", "%2C")
            print(f"::error file={file},line={self.line}::{escape_annotation(self.reason)}")


def escape_annotation(value):
    return value.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def markdown_lines(text):
    """Yield lines outside fenced blocks, keeping their original line numbers."""
    fence = ""
    for number, line in enumerate(text.splitlines(), 1):
        marker = FENCE.match(line)
        if fence:
            if marker and marker[1].startswith(fence) and not marker[2].strip():
                fence = ""
        elif marker and (marker[1][0] == "~" or "`" not in marker[2]):
            fence = marker[1]
        else:
            yield number, line


def heading_title(match):
    return re.sub(r"(?:^|[ \t])#+$", "", match[2]).rstrip()


def heading_slug(title):
    # GitHub slugs use the visible heading text.
    title = INLINE_LINK.sub(r"\g<label>", title)
    title = re.sub(r"</?[A-Za-z][A-Za-z0-9-]*(?:[ \t][^>]*)?/?>", "", title)
    parts = []
    start = 0
    for code in INLINE_CODE.finditer(title):
        parts.append(visible_heading_text(title[start:code.start()]))
        parts.append(code[2])
        start = code.end()
    parts.append(visible_heading_text(title[start:]))
    return "".join(
        char for char in "".join(parts).strip().lower().replace(" ", "-")
        if char in "-_" or unicodedata.category(char)[0] in "LMN"
    )


def visible_heading_text(text):
    text = UNDERSCORE_EMPHASIS.sub(r"\2", text)
    return html.unescape(ESCAPED_PUNCTUATION.sub(r"\1", text))


def anchors(text):
    used = set()
    previous_number, previous_line = 0, ""
    for number, line in markdown_lines(text):
        heading = HEADING.match(line)
        title = None
        if heading:
            title = heading_title(heading)
        elif SETEXT.fullmatch(line) and number == previous_number + 1 and previous_line.strip():
            title = previous_line.strip()

        if title is not None:
            slug = heading_slug(title)
            anchor = slug
            suffix = 0
            while anchor in used:
                suffix += 1
                anchor = f"{slug}-{suffix}"
            used.add(anchor)
            previous_line = ""
        else:
            previous_line = line
        previous_number = number
    return used


def links_on_line(line):
    reference = LINK_REFERENCE.fullmatch(line)
    if reference:
        yield reference["destination"]
        return
    line = INLINE_CODE.sub(lambda match: " " * len(match[0]), line)
    for match in INLINE_LINK.finditer(line):
        yield match["destination"]


def check_links(paths, documents):
    directories = {parent.as_posix() for path in paths for parent in PurePosixPath(path).parents}
    headings = {path: anchors(content) for path, content in documents.items()}
    for file, content in sorted(documents.items()):
        for number, line in markdown_lines(content):
            for raw_destination in links_on_line(line):
                destination = raw_destination.removeprefix("<").removesuffix(">")
                destination = html.unescape(ESCAPED_PUNCTUATION.sub(r"\1", destination))
                try:
                    url = urlsplit(destination)
                except ValueError:
                    # urlsplit rejects some URL authorities, which are outside this check.
                    continue
                if url.scheme or url.netloc or destination.startswith("/"):
                    continue
                target = file
                if url.path:
                    target = posixpath.normpath(posixpath.join(posixpath.dirname(file), unquote(url.path)))
                fragment = unquote(url.fragment)
                if target not in paths and target not in directories:
                    yield Diagnostic(file, number, f"リンク先が存在しません ({destination})")
                elif fragment and target in headings and fragment not in headings[target]:
                    yield Diagnostic(file, number, f"リンク先の見出しが存在しません ({destination})")


def sections(text, title):
    result = []
    current = None
    for number, line in markdown_lines(text):
        heading = HEADING.match(line)
        if heading and len(heading[1]) <= 2:
            current = None
            if heading[1] == "##" and heading_title(heading) == title:
                current = []
                result.append((number, current))
        elif current is not None and line.strip():
            current.append((number, line))
    return result


def cells(line):
    line = line.strip().removeprefix("|")
    if line.endswith("|") and not line.endswith(r"\|"):
        line = line[:-1]
    return tuple(cell.replace(r"\|", "|").strip() for cell in re.split(r"(?<!\\)\|", line))


def cell_text(cell):
    code = INLINE_CODE.fullmatch(cell)
    return code[2].strip() if code else cell


def table_rows(file, lines, header):
    if len(lines) < 2:
        yield Diagnostic(file, lines[0][0], "表の区切り行がありません")
        return
    number, divider = lines[1]
    alignment = cells(divider)
    if (number != lines[0][0] + 1 or len(alignment) != len(header)
            or not all(re.fullmatch(r":?-{3,}:?", col) for col in alignment)):
        yield Diagnostic(file, number, "表の区切り行が列見出しと対応していません")
        return
    previous = number
    for number, line in lines[2:]:
        if number != previous + 1 or "|" not in line:
            break
        previous = number
        row = cells(line)
        if len(row) != len(header):
            yield Diagnostic(file, number, f"表の列数が {len(header)} ではありません")
        else:
            yield number, tuple(cell_text(cell) for cell in row)


def check_moves(body, requires_table, head_paths, read_head):
    matches = sections(body, "移動表")
    if not matches:
        if requires_table:
            yield Diagnostic(PR_BODY, 1, "正本の変更には「## 移動表」が必要です")
        return
    number, content = matches[0]
    if len(matches) > 1:
        yield Diagnostic(PR_BODY, matches[1][0], "「## 移動表」が複数あります")
        return
    if content and content[0][1].strip() == "なし":
        return
    if not content or cells(content[0][1]) != MOVE_HEADER:
        yield Diagnostic(PR_BODY, number, "「移動表」の直下に指定の表か「なし」を記載してください")
        return
    rows = list(table_rows(PR_BODY, content, MOVE_HEADER))
    if not rows:
        yield Diagnostic(PR_BODY, number, "移動表に該当する記述がない場合は「なし」と記載してください")
        return
    for entry in rows:
        if isinstance(entry, Diagnostic):
            yield entry
            continue
        number, (category, _, destination, phrase) = entry
        if category in {"重複", "移動", "意味変更"}:
            if destination not in head_paths:
                yield Diagnostic(PR_BODY, number, f"HEAD に行き先のファイルがありません ({destination})")
            elif not phrase or phrase == "—":
                yield Diagnostic(PR_BODY, number, "行き先に含まれる検索語を記載してください")
            elif phrase not in read_head(destination):
                yield Diagnostic(PR_BODY, number, f"検索語「{phrase}」が行き先にありません ({destination})")
        elif category == "撤回":
            if not re.fullmatch(r"#[0-9]+", destination):
                yield Diagnostic(PR_BODY, number, "撤回の行き先には #番号 を記載してください")
        elif category != "経緯":
            yield Diagnostic(PR_BODY, number, f"未定義の区分です ({category})")


def added_lines(patch):
    number = None
    for line in patch.split("\n"):
        hunk = re.match(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@", line)
        if hunk:
            number = int(hunk[1])
        elif number is not None and line.startswith("+"):
            yield number, line[1:]
            number += 1
        elif number is not None and line.startswith(" "):
            number += 1


def check_append(file, additions):
    for number, line in additions:
        marker = APPEND_MARKER.search(line)
        if marker:
            yield Diagnostic(file, number, f"追加行に積み増しの表現があります ({marker[0]})")


def check_retired(guide, documents):
    matches = sections(guide, "6. 廃止語")
    if not matches:
        yield Diagnostic(GUIDE, 1, "「## 6. 廃止語」が見つかりません")
        return
    if len(matches) > 1:
        yield Diagnostic(GUIDE, matches[1][0], "「## 6. 廃止語」が複数あります")
        return
    number, content = matches[0]
    for index, (_, line) in enumerate(content):
        header = cells(line)
        if "廃止した用語" in header:
            column = header.index("廃止した用語")
            break
    else:
        yield Diagnostic(GUIDE, number, "「廃止した用語」列を含む表が見つかりません")
        return
    terms = set()
    for entry in table_rows(GUIDE, content[index:], header):
        if isinstance(entry, Diagnostic):
            yield entry
        else:
            row_number, row = entry
            if row[column]:
                terms.add(row[column])
            elif any(row):
                yield Diagnostic(GUIDE, row_number, "廃止した用語を記載してください")
    if not terms:
        return
    terms = sorted(terms)
    for file, content in sorted(documents.items()):
        for number, line in enumerate(content.splitlines(), 1):
            for term in terms:
                if term in line:
                    yield Diagnostic(file, number, f"廃止語が残っています ({term})")


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT).decode("utf-8")


def nul_fields(output):
    return output.split("\0")[:-1]


def tracked_documents():
    paths = {path for path in nul_fields(git("ls-files", "-z")) if (ROOT / path).exists()}
    documents = {
        path: (ROOT / path).read_text(encoding="utf-8")
        for path in paths if path.lower().endswith(".md")
    }
    return paths, documents


def pr_changes(merge_base, head):
    fields = iter(nul_fields(git("diff", "--name-status", "-z", "--find-renames", merge_base, head)))
    for status in fields:
        path = next(fields)
        if status.startswith(("R", "C")):
            yield path, next(fields)
        elif status == "A":
            yield None, path
        elif status == "D":
            yield path, None
        else:
            yield path, path


def is_spec(path):
    return path is not None and path.startswith(SPECS) and path.lower().endswith(".md")


def run_checks(check, base):
    if check in {"links", "retired", "all"}:
        paths, documents = tracked_documents()
        if check in {"links", "all"}:
            yield from check_links(paths, documents)
        if check in {"retired", "all"}:
            relevant = {path: text for path, text in documents.items() if path.startswith((SPECS, DESIGNS))}
            yield from check_retired(documents.get(GUIDE, ""), relevant)
    if base is None or check not in {"moves", "append", "all"}:
        return

    head = git("rev-parse", "HEAD").strip()
    merge_base = git("merge-base", "--", base, head).strip()
    changes = list(pr_changes(merge_base, head))

    def read_head(path):
        return git("cat-file", "blob", f"{head}:{path}")

    if check in {"moves", "all"}:
        requires_table = any(is_spec(old) or is_spec(new) for old, new in changes)
        head_paths = set(nul_fields(git("ls-tree", "-r", "--name-only", "-z", head)))
        body = os.environ.get("DOCS_PR_BODY", "")
        yield from check_moves(body, requires_table, head_paths, read_head)
    if check in {"append", "all"}:
        for old, new in changes:
            if not is_spec(new):
                continue
            if old is None:
                additions = enumerate(read_head(new).splitlines(), 1)
            else:
                patch = git("diff", "--no-ext-diff", "--no-textconv", "--no-color", "--unified=0",
                            f"{merge_base}:{old}", f"{head}:{new}")
                additions = added_lines(patch)
            yield from check_append(new, additions)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("check", choices=("links", "moves", "append", "retired", "all"))
    parser.add_argument("--base", help="PR base ref or commit used to find the merge base with HEAD")
    args = parser.parse_args()
    if args.check in {"moves", "append"} and not args.base:
        parser.error(f"{args.check} requires --base")
    failed = False
    try:
        for diagnostic in run_checks(args.check, args.base):
            diagnostic.print()
            failed = True
    except (OSError, subprocess.CalledProcessError, UnicodeError) as error:
        Diagnostic("scripts/check_docs.py", 1, str(error)).print()
        failed = True
    if not failed:
        print(f"Documentation check passed ({args.check}).")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
