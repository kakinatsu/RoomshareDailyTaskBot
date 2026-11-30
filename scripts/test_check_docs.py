import contextlib
import io
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import check_docs as docs


class LinksTest(unittest.TestCase):
    def test_relative_destinations_and_duplicate_anchors(self):
        documents = {
            "docs/readme.md": (
                "[first](<a b.md#見出し>) [second](<a b.md#見出し-1>)\n"
                "[self](#概要) [directory](archive/) [source](ui.mjs#L47)\n"
                "[reference][section]\n"
                "[section]: a%20b.md#見出し-1\n"
                "概要\n----\n"
                "```markdown\n[example](missing.md)\n```\n"
                "~~~text\n[example](missing.md)\n~~~\n"
                "`[example](missing.md)` [external](https://example.test/a)\n"
            ),
            "docs/a b.md": "## 見出し\n## 見出し\n",
            "docs/archive/old.md": "# Old\n",
        }
        self.assertEqual(list(docs.check_links({*documents, "docs/ui.mjs"}, documents)), [])

    def test_missing_paths_and_headings_report_each_link(self):
        documents = {
            "docs/archive/old.md": (
                "[file](../missing.md) [anchor](../current.md#見出し-2)\n"
                "[self](#hidden)\n"
                "```markdown\n## hidden\n```\n"
                "[reference]: missing.md\n"
            ),
            "docs/current.md": "## 見出し\n## 見出し\n",
        }
        result = list(docs.check_links(set(documents), documents))
        self.assertEqual([(item.file, item.line) for item in result],
                         [("docs/archive/old.md", line) for line in (1, 1, 2, 6)])
        self.assertIn("リンク先が存在しません", result[0].reason)
        self.assertIn("見出しが存在しません", result[1].reason)

    def test_slug_uses_visible_heading_text_and_skips_used_suffixes(self):
        text = (
            "## **API** [リンク](a.md) &amp; `custom_id` ##\n"
            "# 同名\n# 同名-1\n# 同名\n"
            "# _強調_ `_code_`\n"
        )
        self.assertEqual(docs.anchors(text),
                         {"api-リンク--custom_id", "同名", "同名-1", "同名-2", "強調-_code_"})


class MovesTest(unittest.TestCase):
    destination = docs.SPECS + "仕様書.md"
    header = "## 移動表\n\n| 区分 | 旧の記述（要約） | 行き先 | 検索語 |\n|---|---|---|---|\n"

    def check(self, body, requires_table=True):
        files = {self.destination: "初回処理予定日時は作成後に変更できません。"}
        return list(docs.check_moves(body, requires_table, files.keys(), files.__getitem__))

    def test_all_five_categories(self):
        body = self.header + "\n".join(
            f"| {category} | 旧記述 | `{self.destination}` | 作成後に変更できません |"
            for category in ("重複", "移動", "意味変更")
        )
        body += "\n| 撤回 | 旧記述 | #25 | — |\n| 経緯 | 旧記述 | — | — |\n"
        self.assertEqual(self.check(body), [])

    def test_bad_rows(self):
        body = self.header + (
            f"| 移動 | 旧記述 | {self.destination} | 作成後は変更できません |\n"
            "| 違う区分 | 旧記述 | — | — |\n"
            "| 撤回 | 旧記述 | 25 | — |\n"
            "| 意味変更 | 旧記述 | missing.md | 語 |\n"
            f"| 重複 | 旧記述 | {self.destination} | |\n"
        )
        result = self.check(body)
        self.assertEqual([item.line for item in result], [5, 6, 7, 8, 9])
        for item, reason in zip(result, ("検索語", "未定義", "#番号", "HEAD", "検索語"), strict=True):
            self.assertEqual(item.file, docs.PR_BODY)
            self.assertIn(reason, item.reason)

    def test_none_and_missing_heading(self):
        self.assertEqual(self.check("## 移動表\n\nなし\n\n---\nPR footer"), [])
        self.assertEqual(self.check("", requires_table=False), [])
        result = self.check("```markdown\n## 移動表\nなし\n```")
        self.assertEqual(len(result), 1)
        self.assertIn("## 移動表", result[0].reason)

    def test_malformed_table(self):
        result = self.check(self.header + "| 移動 | 旧記述 |\n")
        self.assertEqual(len(result), 1)
        self.assertEqual(result[0].line, 5)
        self.assertIn("なし", self.check(self.header)[0].reason)


class AppendTest(unittest.TestCase):
    def test_only_added_lines_and_specific_markers(self):
        patch = (
            "--- a/仕様書.md\n+++ b/仕様書.md\n"
            "@@ -5,3 +5,4 @@\n"
            " 2026-11-13追記\n"
            "-今回の追加\n"
            "+追記型の台帳、差分を追記する、今回の精算案\n"
            "+2026-11-20追記\n"
            " 現在の記述\n"
            "@@ -10,0 +12,2 @@\n"
            "+（2026-11-07改訂）\n"
            "+++ 今回の追加確認\n"
        )
        result = list(docs.check_append(docs.SPECS + "仕様書.md", docs.added_lines(patch)))
        self.assertEqual([item.line for item in result], [7, 12, 13])
        for item, marker in zip(result, ("2026-11-20追記", "2026-11-07改訂", "今回の追加"), strict=True):
            self.assertIn(marker, item.reason)


class RetiredTest(unittest.TestCase):
    header = "## 6. 廃止語\n\n| 廃止した用語 | 代わりの用語 | 廃止したPR |\n|---|---|---|\n"
    files = {
        docs.SPECS + "UI画面設計.md": "新しい名前\n正規の親Bot投稿\n",
        docs.DESIGNS + "設計書.md": "正規の親Bot投稿",
    }

    def test_empty_table(self):
        guide = self.header + "\n## 7. 補足\n\n| 正規の親Bot投稿 | 新しい名前 | #31 |\n"
        self.assertEqual(list(docs.check_retired(guide, self.files)), [])

    def test_one_term(self):
        guide = self.header + "| `正規の親Bot投稿` | 新しい名前 | #31 |\n"
        result = list(docs.check_retired(guide, self.files))
        self.assertEqual({(item.file, item.line) for item in result},
                         {(docs.SPECS + "UI画面設計.md", 2), (docs.DESIGNS + "設計書.md", 1)})
        self.assertEqual(list(docs.check_retired(guide, {"new.md": "新しい名前"})), [])


class GitIntegrationTest(unittest.TestCase):
    def test_pr_uses_merge_base_head_and_added_lines(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(docs, "ROOT", Path(directory)):
            self.git("init", "-q")
            source = docs.SPECS + "仕様書.md"
            self.write(source, "# 仕様書\n2026-11-13追記\n")
            self.write("destination.md", "古い語句\n")
            common = self.commit()
            self.write(source, "# 仕様書\n2026-11-13追記\n2026-11-20追記\n")
            self.write("destination.md", "新しい語句\n")
            self.commit()
            self.git("branch", "pr")
            self.git("checkout", "--detach", common)
            self.write(source, "# 仕様書\n2026-11-13追記\n別の修正\n")
            base = self.commit()
            self.git("checkout", "pr")
            self.write("destination.md", "作業ツリーの語句\n")

            body = MovesTest.header + "| 移動 | 旧記述 | destination.md | 新しい語句 |\n"
            with patch.dict(os.environ, DOCS_PR_BODY=body):
                self.assertEqual(list(docs.run_checks("moves", base)), [])
            with patch.dict(os.environ, DOCS_PR_BODY=body.replace("新しい語句", "作業ツリーの語句")):
                self.assertEqual(len(list(docs.run_checks("moves", base))), 1)
            result = list(docs.run_checks("append", base))
            self.assertEqual([(item.file, item.line) for item in result], [(source, 3)])

    def test_pr_detects_removed_spec_and_does_not_recheck_unchanged_rename_lines(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(docs, "ROOT", Path(directory)):
            self.git("init", "-q")
            source = docs.SPECS + "仕様書.md"
            self.write(source, "# 仕様書\n2026-11-13追記\n")
            base = self.commit()
            self.git("mv", source, docs.SPECS + "新仕様書.md")
            renamed = self.commit()
            self.assertEqual(list(docs.run_checks("append", base)), [])
            self.git("mv", docs.SPECS + "新仕様書.md", "移動先.md")
            self.commit()
            with patch.dict(os.environ, DOCS_PR_BODY=""):
                self.assertEqual(len(list(docs.run_checks("moves", renamed))), 1)

    def git(self, *args):
        return subprocess.check_output(
            ["git", "-c", "user.name=Docs Test", "-c", "user.email=docs@example.test",
             "-c", "commit.gpgsign=false", *args],
            cwd=docs.ROOT,
            stderr=subprocess.PIPE,
        ).decode("utf-8").strip()

    def write(self, path, text):
        target = docs.ROOT / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")


class DiagnosticTest(unittest.TestCase):
    def test_actions_annotation_escapes_properties(self):
        output = io.StringIO()
        with patch.dict(os.environ, GITHUB_ACTIONS="true"), contextlib.redirect_stdout(output):
            docs.Diagnostic("a,b.md", 8, "100%").print()
        self.assertEqual(output.getvalue().splitlines(),
                         ["error: a,b.md:8: 100%", "::error file=a%2Cb.md,line=8::100%25"])


if __name__ == "__main__":
    unittest.main()
