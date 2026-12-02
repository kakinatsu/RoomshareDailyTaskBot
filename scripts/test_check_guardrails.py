import tempfile
import unittest
from pathlib import Path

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
    def test_rejects_forbidden_markers_with_line_numbers(self):
        sample = "\n".join([
            "fn ok() {}",
            "// " + "TO" + "DO: later",
            "// " + "FIX" + "ME: broken",
            "// " + "HA" + "CK for now",
            "// temporary Work" + "around here",
        ])
        found = list(guardrails.marker_violations("crates/worker/src/http.rs", sample))
        self.assertEqual(
            found,
            [
                ("crates/worker/src/http.rs", 2, "TO" + "DO"),
                ("crates/worker/src/http.rs", 3, "FIX" + "ME"),
                ("crates/worker/src/http.rs", 4, "HA" + "CK"),
                ("crates/worker/src/http.rs", 5, "Work" + "around"),
            ],
        )

    def test_ignores_lowercase_todo_lint_and_substrings(self):
        sample = "\n".join([
            'todo = "deny"',
            "fn mytodo_shadowhack() {}",
        ])
        self.assertEqual(list(guardrails.marker_violations("crates/domain/Cargo.toml", sample)), [])

    def test_check_repository_scans_temp_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            bad = root / "crates" / "worker" / "src" / "helper.rs"
            bad.parent.mkdir(parents=True)
            bad.write_text("// " + "X" + "XX remove\n", encoding="utf-8")
            errors = guardrails.check_repository(root)
            self.assertEqual(len(errors), 2)
            self.assertTrue(any("helper.rs" in e and "generic" in e for e in errors))
            self.assertTrue(any("helper.rs:1" in e and ("X" + "XX") in e for e in errors))


if __name__ == "__main__":
    unittest.main()
