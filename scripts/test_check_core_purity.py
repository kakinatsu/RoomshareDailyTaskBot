import unittest

import check_core_purity as purity


def metadata(edges):
    """edges: {package: [(dependency, kind)]}; kind is None (normal), "build" or "dev"."""
    names = set(edges) | {d for deps in edges.values() for d, _ in deps}
    return {
        "packages": [{"id": n, "name": n} for n in names],
        "resolve": {
            "nodes": [
                {"id": n, "deps": [{"pkg": d, "dep_kinds": [{"kind": k}]} for d, k in edges.get(n, [])]}
                for n in names
            ]
        },
    }


class PurityTest(unittest.TestCase):
    def test_pure_crates_with_only_math_dependencies_pass(self):
        m = metadata({
            "roomshare-application": [("roomshare-domain", None)],
            "roomshare-domain": [("num-bigint", None), ("proptest", "dev")],
        })
        self.assertEqual(list(purity.violations(m)), [])

    def test_indirect_serde_dependency_is_reported_with_its_path(self):
        m = metadata({
            "roomshare-application": [("roomshare-domain", None)],
            "roomshare-domain": [("num-bigint", None)],
            "num-bigint": [("serde", None)],
        })
        self.assertIn(
            ("roomshare-application", ["roomshare-application", "roomshare-domain", "num-bigint", "serde"]),
            list(purity.violations(m)),
        )

    def test_worker_and_serde_json_are_forbidden(self):
        m = metadata({"roomshare-application": [("worker", None), ("serde_json", "build")]})
        self.assertEqual(
            sorted(path[-1] for _, path in purity.violations(m)),
            ["serde_json", "worker"],
        )

    def test_dev_only_dependency_on_serde_is_allowed(self):
        m = metadata({"roomshare-application": [("serde_json", "dev")]})
        self.assertEqual(list(purity.violations(m)), [])

    def test_dependency_used_both_normally_and_in_tests_is_reported(self):
        names = {"roomshare-application", "serde"}
        m = {
            "packages": [{"id": n, "name": n} for n in names],
            "resolve": {"nodes": [
                {"id": "roomshare-application", "deps": [{"pkg": "serde", "dep_kinds": [{"kind": "dev"}, {"kind": None}]}]},
                {"id": "serde", "deps": []},
            ]},
        }
        self.assertEqual([path[-1] for _, path in purity.violations(m)], ["serde"])

    def test_similar_names_are_not_confused(self):
        self.assertFalse(purity.forbidden("serdeish"))
        self.assertTrue(purity.forbidden("serde_derive"))
        self.assertTrue(purity.forbidden("wasm-bindgen-futures"))
        self.assertTrue(purity.forbidden("rand_core"))
        self.assertFalse(purity.forbidden("random-thing"))

    def test_tree_output_keeps_each_path(self):
        output = "\n".join([
            "0roomshare-application v0.1.0 (/repo/crates/application)",
            "1roomshare-domain v0.1.0 (/repo/crates/domain)",
            "2chrono v0.4.45",
            "3js-sys v0.3.80",
            "2num-bigint v0.4.8",
            "1num-traits v0.2.19",
        ])
        m = purity.tree_metadata(output)
        self.assertIn(
            ("roomshare-application", ["roomshare-application", "roomshare-domain", "chrono", "js-sys"]),
            list(purity.violations(m)),
        )


if __name__ == "__main__":
    unittest.main()
