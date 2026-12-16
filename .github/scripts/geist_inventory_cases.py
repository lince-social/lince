"""Source review fixtures for the isolated Actions checkout."""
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


class PrivateButton(unittest.TestCase):
    def setUp(self):
        self.panel = "fiote-castle/src/session.rs"
        self.catalog = "interface/src/geist/control.rs::catalog"
        self.source = dict(source_id="a" * 64, kind="control", symbol="look::button", file=self.panel)
        handler = "interface/src/geist/control.rs::invoke"
        cases = dict(positive="activated", refusal="denied")
        mapping = dict(operation="key", family="controls", member="activate", handler=handler,
                       cases=cases, via=[self.catalog], reason="Private button uses the guarded catalogue.")
        self.record = dict(at=self.panel + "::operator_button#1", targets={"look::button": mapping})
        self.operations = {"key": dict(family="controls", declaration="activate", expected_cases=cases,
                                       routes=[dict(linked=True, handler=handler)])}
        self.evidence = {"key": dict(direct_positive_and_negative=True)}
        self.routes = {"controls": {"handlers": {self.panel: ["operator_button"]}}}
        name = "private_fiote_tokens_decisions_and_confirmations_deny_even_stale_controls"
        self.links = {"case_sources": {"interface/src/geist/coverage_tests/voice_tests.rs": [name]}}
        self.run = dict(case="test-interface-lince_interface", outcome="pass", log_sha256="b" * 64,
                        cases={"geist::coverage_tests::voice_tests::" + name: "ok"})
        self.reasons = []

    def reconcile(self):
        return API["reconcile_sources"]([(self.source, self.record)], self.operations, self.evidence,
                                        {self.catalog}, self.routes, self.links, {"runs": [self.run]},
                                        self.reasons)

    def test_expanding_target_links_preserves_the_native_handler_registry(self):
        review = self.reconcile()
        self.assertEqual(self.reasons, [])
        authority = review["sources"][self.source["source_id"]]["authority"]
        self.assertIs(authority["delegable"], False)
        self.assertEqual(authority["guard"], "geist-authority")
        self.assertEqual(authority["log_sha256"], self.run["log_sha256"])

    def test_private_case_cannot_replace_a_missing_mounted_activation_pair(self):
        self.evidence["key"]["direct_positive_and_negative"] = False
        review = self.reconcile()
        self.assertEqual(review["sources"], {})
        self.assertEqual(review["awaiting_owner_pair"]["key"],
                         [dict(source=self.source["source_id"], member="look::button")])
        self.assertIn("Missing the reviewed Fiote operator button", self.reasons)

    def test_successful_individual_case_cannot_hide_a_failed_program(self):
        self.run["outcome"] = "fail"
        self.reconcile()
        self.assertNotIn("authority", self.record)
        self.assertIn("Missing the mounted Fiote operator-only refusal case", self.reasons)

    def test_ordinary_activation_cannot_replace_a_missing_private_handler(self):
        self.routes["controls"]["handlers"].clear()
        self.reconcile()
        self.assertNotIn("authority", self.record)
        self.assertIn("The Fiote operator button must retain its private catalogue guard", self.reasons)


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
