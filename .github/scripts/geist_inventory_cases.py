"""Negative source review fixtures for the isolated Actions checkout."""
import copy
import runpy
import unittest
from pathlib import Path

API = runpy.run_path(str(Path(__file__).with_name("geist_inventory.py")))
CHECK = API["classify_supporting_type"]


class MultiTarget(unittest.TestCase):
    def setUp(self):
        self.review = dict(links={"add": {"operation": "a"}, "remove": {"operation": "b"}},
                           sources=[{"at": "file::Gesture", "targets": {"Assign": ["add", "remove"]}}])

    def test_both_witnesses_remain_required(self):
        record, = API["source_routes"](self.review)
        self.assertEqual([(k, v["operation"]) for k, v in API["target_routes"](record["targets"])],
                         [("Assign", "a"), ("Assign", "b")])

    def test_missing_duplicate_and_unresolved_targets(self):
        for names in ([], ["add"], ["add", "add"], ["add", "unknown"]):
            self.review["sources"][0]["targets"]["Assign"] = names
            with self.assertRaises(ValueError):
                list(API["source_routes"](self.review))

    def test_different_names_cannot_reuse_one_operation(self):
        self.review["links"]["remove"]["operation"] = "a"
        with self.assertRaises(ValueError):
            list(API["source_routes"](self.review))


class Standalone(unittest.TestCase):
    def test_protocol_review_requires_a_library_without_resolved_consumers(self):
        check = API["check_standalone"]
        graph = [{"name": "host"}]
        package = {"entry_points": ["crates/host/src/lib.rs"]}
        check("host", package, graph)
        for dependency in ("host", "host 0.1.0", "host 0.1.0 (path+file:///test)"):
            with self.assertRaises(ValueError):
                check("host", package, [*graph, {"name": "client", "dependencies": [dependency]}])
        with self.assertRaises(ValueError):
            check("host", package, [])
        with self.assertRaises(ValueError):
            check("host", {"entry_points": ["crates/host/src/main.rs"]}, graph)


class Modules(unittest.TestCase):
    def test_nested_fixture_uses_the_same_boundary_as_its_parent(self):
        for file in ("geist/coverage_tests.rs", "geist/coverage_tests/chair_tests/voice.rs",
                     "owner/tests/positive.rs", "examples/test.rs"):
            self.assertTrue(API["test_module"](Path(file)))
        for file in ("geist/coverage.rs", "geist/media/voice.rs", "tests_panel/handles.rs",
                     "testbench/owner.rs", "owner/preview.rs"):
            self.assertFalse(API["test_module"](Path(file)))


class Inventory(unittest.TestCase):
    def setUp(self):
        self.entry = dict(source_id="a" * 64, file="native/src/feature.rs", kind="family",
                          symbol="Position", mapped=[], members=[dict(symbol="X"), dict(symbol="Y")])
        self.via = ["native/src/feature.rs::place"]
        self.review = dict(source=self.entry["source_id"], at="native/src/feature.rs::Position",
                           reason="The position parameter belongs to the Place operation.",
                           via=list(self.via), role="parameter", members=["X", "Y"],
                           parents=[["placement", "place"]])
        self.native = {("placement", "place"): [dict(key="b" * 64, source_linked=True)]}

    def check(self):
        return CHECK(self.entry, {"supporting": self.review}, self.via, self.native)

    def test_nested_input_keeps_its_parent_and_all_arms(self):
        self.assertEqual(self.check()["parent_keys"], ["b" * 64])
        self.assertNotIn("direct_positive_and_negative", self.check())
        self.assertEqual(self.check()["members"], ["X", "Y"])

    def test_changed_source_control_new_arm_and_mapped_command_cannot_hide(self):
        for change in [dict(kind="control"), dict(mapped=["placement"]),
                       dict(members=[*self.entry["members"], dict(symbol="Z")]),
                       dict(source_id="c" * 64), dict(file="elsewhere.rs")]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                CHECK(dict(self.entry, **change), {"supporting": self.review}, self.via, self.native)

    def test_evidence_cannot_fall_back_to_another_route_or_stale_consumer(self):
        for change in [dict(via=[]), dict(via=["another::place"]), dict(parents=[]),
                       dict(parents=[["placement", "some"]]), dict(role="action"),
                       dict(reason=""), dict(members=["X"]), dict(operation="untested")]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                CHECK(self.entry, {"supporting": dict(self.review, **change)}, self.via, self.native)
        missing = copy.deepcopy(self.native)
        missing["placement", "place"][0]["source_linked"] = False
        with self.assertRaises(ValueError):
            CHECK(self.entry, {"supporting": self.review}, self.via, missing)
        self.native["placement", "place"] *= 2
        with self.assertRaises(ValueError):
            self.check()


if __name__ == "__main__":
    unittest.main()
