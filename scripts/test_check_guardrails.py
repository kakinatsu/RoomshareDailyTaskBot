from contextlib import redirect_stdout
from io import StringIO
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import check_guardrails as guardrails


class GenericNameTest(unittest.TestCase):
    def test_rejects_generic_file_and_directory_names_under_crate_src(self):
        paths = [
            "crates/worker/src/util.rs",
            "crates/worker/src/helpers.rs",
            "crates/domain/src/common/mod.rs",
            "crates/application/src/billing/utils/amount.rs",
        ]
        found = list(guardrails.generic_name_violations(paths))
        self.assertEqual(
            found,
            [
                ("crates/worker/src/util.rs", "util.rs"),
                ("crates/worker/src/helpers.rs", "helpers.rs"),
                ("crates/domain/src/common/mod.rs", "common"),
                ("crates/application/src/billing/utils/amount.rs", "utils"),
            ],
        )

    def test_allows_integration_test_common_and_specific_module_names(self):
        paths = [
            "crates/worker/tests/common/mod.rs",
            "crates/worker/src/billing_http.rs",
            "crates/domain/src/utility_bill.rs",
            "scripts/common.py",
        ]
        self.assertEqual(list(guardrails.generic_name_violations(paths)), [])


class MarkerTest(unittest.TestCase):
    def test_rejects_forbidden_markers_including_japanese_adjacent(self):
        sample = "\n".join([
            "fn ok() {}",
            "// " + "TO" + "DO: later",
            "// あとで" + "TO" + "DO",
            "// " + "FIX" + "ME直して",
            "// " + "HA" + "CK for now",
            "// 暫定Work" + "around対応",
        ])
        found = list(guardrails.marker_violations("crates/worker/src/http.rs", sample))
        self.assertEqual(
            found,
            [
                ("crates/worker/src/http.rs", 2, "TO" + "DO"),
                ("crates/worker/src/http.rs", 3, "TO" + "DO"),
                ("crates/worker/src/http.rs", 4, "FIX" + "ME"),
                ("crates/worker/src/http.rs", 5, "HA" + "CK"),
                ("crates/worker/src/http.rs", 6, "Work" + "around"),
            ],
        )

    def test_ignores_lowercase_todo_lint_and_ascii_substrings(self):
        sample = "\n".join([
            'todo = "deny"',
            "fn mytodo_shadowhack() {}",
            "const TODO_ITEM: usize = 1;",
        ])
        self.assertEqual(list(guardrails.marker_violations("crates/domain/Cargo.toml", sample)), [])


class ProductionAttributeTest(unittest.TestCase):
    def test_rejects_inner_allow_and_blacklisted_suppressions_in_production_src(self):
        sample = "\n".join([
            '#![' + 'allow(clippy::unwrap_used, reason = "あとで")]',
            '#[expect(clippy::panic, reason = "あとで")]',
            '#[cfg_attr(not(test), expect(clippy::expect_used, reason = "あとで"))]',
            '#![cfg_attr(not(target_arch = "wasm32"), allow(unused_macros, reason = "抜け道"))]',
            '#![cfg_attr(all(), cfg_attr(not(test), allow(dead_code, reason = "入れ子抜け道")))]',
            '#[expect(clippy :: unwrap_used, reason = "空白すり抜け")]',
            '#[expect(clippy::unreachable, clippy::float_arithmetic, clippy::string_slice, reason = "x")]',
            "fn f() {}",
        ])
        found = list(guardrails.production_attribute_violations("crates/domain/src/x.rs", sample))
        self.assertEqual(
            found,
            [
                ("crates/domain/src/x.rs", 1, "forbidden inner #![allow(...)] in production code"),
                ("crates/domain/src/x.rs", 1, "forbidden suppression of 'unwrap_used' in production code"),
                ("crates/domain/src/x.rs", 2, "forbidden suppression of 'panic' in production code"),
                ("crates/domain/src/x.rs", 3, "forbidden suppression of 'expect_used' in production code"),
                ("crates/domain/src/x.rs", 4, "forbidden inner #![allow(...)] in production code"),
                ("crates/domain/src/x.rs", 5, "forbidden inner #![allow(...)] in production code"),
                ("crates/domain/src/x.rs", 6, "forbidden suppression of 'unwrap_used' in production code"),
                ("crates/domain/src/x.rs", 7, "forbidden suppression of 'unreachable' in production code"),
                ("crates/domain/src/x.rs", 7, "forbidden suppression of 'float_arithmetic' in production code"),
                ("crates/domain/src/x.rs", 7, "forbidden suppression of 'string_slice' in production code"),
            ],
        )

    def test_allows_legitimate_production_expect_and_test_only_cfg_attr(self):
        sample = "\n".join([
            '#![cfg_attr(test, allow(clippy::unwrap_used, clippy::panic, reason = "試験用"))]',
            '#![cfg_attr(not(target_arch = "wasm32"), expect(unused_macros, reason = "wasm限定"))]',
            '#[expect(clippy::arithmetic_side_effects, reason = "u32上限で溢れない")]',
            "pub fn f() {}",
            "#[cfg(test)]",
            "mod tests {",
            '    #![allow(clippy::unwrap_used, reason = "試験用")]',
            '    #[expect(clippy::panic, reason = "試験用")]',
            "    fn t() {}",
            "}",
        ])
        self.assertEqual(
            list(guardrails.production_attribute_violations("crates/domain/src/lib.rs", sample)),
            [],
        )

    def test_skips_test_files_and_build_scripts(self):
        sample = '#![allow(clippy::unwrap_used, clippy::panic, reason = "試験用")]\n'
        for path in [
            "crates/domain/src/billing/tests.rs",
            "crates/worker/tests/accounting.rs",
            "crates/worker/build.rs",
        ]:
            self.assertEqual(
                list(guardrails.production_attribute_violations(path, sample)),
                [],
            )

    def test_ignores_attributes_inside_comments_and_strings(self):
        sample = "\n".join([
            '// #![allow(clippy::unwrap_used)]',
            'const DOC: &str = "#[expect(clippy::panic, reason = \\"x\\")]";',
        ])
        self.assertEqual(
            list(guardrails.production_attribute_violations("crates/worker/src/http.rs", sample)),
            [],
        )

    def test_check_repository_scans_temp_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bad = root / "crates" / "worker" / "src" / "helper.rs"
            bad.parent.mkdir(parents=True)
            bad.write_text(
                "// あとで" + "X" + "XX\n#![allow(clippy::todo, reason = \"x\")]\n",
                encoding="utf-8",
            )
            errors = guardrails.check_repository(root)
            self.assertEqual(len(errors), 4)
            self.assertTrue(any("helper.rs" in e and "generic" in e for e in errors))
            self.assertTrue(any("helper.rs:1" in e and ("X" + "XX") in e for e in errors))
            self.assertTrue(any("helper.rs:2" in e and "inner #![allow(...)]" in e for e in errors))
            self.assertTrue(any("helper.rs:2" in e and "'todo'" in e for e in errors))



class WorkerPersistenceTest(unittest.TestCase):
    def test_配線以外では参照の書き方にかかわらず検査が失敗する(self):
        path = "crates/worker/src/discord/nested.rs"
        message = f"{path}:3: roomshare_persistence is only allowed in crates/worker/src/wiring.rs"
        prefix = "/* 配線の例\n   roomshare_persistence */\n"
        cases = [
            "use roomshare_persistence::{record, task};",
            "fn store() -> ::roomshare_persistence::task::Store {}",
            "extern crate roomshare_persistence as db;",
            "use r#roomshare_persistence /* comment */ ::task as db;",
            "macro_rules! adapter { () => { roomshare_persistence::task::Store } }",
        ]
        for code in cases:
            with self.subTest(code=code), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                source = root / path
                source.parent.mkdir(parents=True)
                source.write_text(prefix + code, encoding="utf-8")
                output = StringIO()
                with patch.object(guardrails, "ROOT", root), redirect_stdout(output):
                    result = guardrails.main()
                self.assertEqual((result, output.getvalue()), (1, f"error: {message}\n"))

    def test_配線からは永続化型を別名やグループ経由でも再公開できない(self):
        path = "crates/worker/src/wiring.rs"
        cases = [
            "pub use roomshare_persistence::task::d1::D1TaskStore;",
            "pub(crate) use ::roomshare_persistence::{task::d1::{D1TaskStore as Store}};",
            "pub(in crate) /* 配線 */ use r#roomshare_persistence::task::*;",
            "use roomshare_persistence::task::d1::D1TaskStore as Db; pub(crate) use self::Db as Store;",
            "use roomshare_persistence::task as db; pub(super) use db::d1::D1TaskStore as Store;",
            "pub(crate) extern crate roomshare_persistence as db;",
            "pub\n(crate)use\nroomshare_persistence as db;",
            "pub type Store = roomshare_persistence::task::d1::D1TaskStore;",
            "pub(crate) type Store = ::roomshare_persistence::record::d1::D1Accounting;",
            "pub(in crate) /* 配線 */ type Store = roomshare_persistence::task::d1::D1TaskStore;",
            "use roomshare_persistence::task::d1::D1TaskStore as Db; pub(super) type Store = Db;",
            "use roomshare_persistence::task as db; pub\n(crate)type\nStore = db::d1::D1TaskStore;",
        ]
        for code in cases:
            with self.subTest(code=code), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                source = root / path
                source.parent.mkdir(parents=True)
                source.write_text("// 配線の例\n" + code, encoding="utf-8")
                output = StringIO()
                with patch.object(guardrails, "ROOT", root), redirect_stdout(output):
                    result = guardrails.main()
                self.assertEqual(
                    (result, output.getvalue()),
                    (1, f"error: {path}:2: wiring.rs must not re-export imports or expose type aliases\n"),
                )

    def test_配線での参照と他ファイルでの説明や文字列は許可する(self):
        cases = [
            ("crates/worker/src/wiring.rs", "use roomshare_persistence::task;"),
            ("crates/worker/src/wiring.rs", "pub(self) use roomshare_persistence::record;"),
            ("crates/worker/src/wiring.rs", "type Store = roomshare_persistence::task::d1::D1TaskStore;"),
            ("crates/worker/src/wiring.rs", "pub(self) type LocalStore = roomshare_persistence::record::d1::D1Accounting;"),
            ("crates/worker/src/wiring.rs", "/* pub(crate) type Store = roomshare_persistence::record::d1::D1Accounting; */"),
            ("crates/worker/src/wiring.rs", 'const ALIAS_DOC: &str = "pub type Store = roomshare_persistence::task::d1::D1TaskStore;";'),
            ("crates/worker/src/wiring.rs", "pub(crate) fn task() -> impl TaskStore { task::make() }"),
            ("crates/worker/src/wiring.rs", "/* pub(crate) use roomshare_persistence::record; */"),
            ("crates/worker/src/wiring.rs", 'const DOC: &str = r#"pub use roomshare_persistence::task;"#;'),
            ("crates/worker/tests/example.rs", "use roomshare_persistence::task;"),
            ("crates/persistence/src/lib.rs", "extern crate self as roomshare_persistence;"),
            ("crates/worker/src/discord/interaction.rs", "// roomshare_persistence::task"),
            ("crates/worker/src/discord/interaction.rs", 'const DOC: &str = r#"roomshare_persistence"#;'),
            ("crates/worker/src/discord/interaction.rs", "fn roomshare_persistence_status() {}"),
        ]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for path, code in cases:
                source = root / path
                source.parent.mkdir(parents=True, exist_ok=True)
                with source.open("a", encoding="utf-8") as f:
                    f.write(code + "\n")
            output = StringIO()
            with patch.object(guardrails, "ROOT", root), redirect_stdout(output):
                result = guardrails.main()
            self.assertEqual((result, output.getvalue()), (0, "Guardrails check passed.\n"))


if __name__ == "__main__":
    unittest.main()
