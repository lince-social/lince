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
        self.source = dict(source_id="a" * 64, kind="control", symbol="look::make_button", file=self.panel)
        handler = "interface/src/geist/control.rs::invoke"
        cases = dict(positive="activated", refusal="denied")
        mapping = dict(operation="key", family="controls", member="activate", handler=handler,
                       cases=cases, via=[self.catalog, self.panel + "::operator_button"], reason="Private button uses the guarded catalogue.")
        self.record = dict(at=self.panel + "::plain#3", targets={"look::make_button": mapping})
        self.operations = {"key": dict(family="controls", declaration="activate", expected_cases=cases,
                                       routes=[dict(linked=True, handler=handler)])}
        self.evidence = {"key": dict(direct_positive_and_negative=True)}
        self.routes = {"controls": {"handlers": {self.panel: ["operator_button"]}}}
        names = ["private_fiote_tokens_decisions_and_confirmations_deny_even_stale_controls",
                 "project_grants_and_coding_preferences_stay_local_including_the_open_menu",
                 "fiote_chat_only_is_a_personal_choice_in_a_narrow_new_thread",
                 "all_nine_voice_actions_need_a_separate_local_choice_and_review"]
        self.links = {"case_sources": {"interface/src/geist/coverage_tests/voice_tests.rs": names}}
        self.run = dict(case="test-interface-lince_interface", outcome="pass", log_sha256="b" * 64,
                        cases={"geist::coverage_tests::voice_tests::" + name: "ok" for name in names})
        self.reasons = []

    def reconcile(self):
        return API["reconcile_sources"]([(self.source, self.record)], self.operations, self.evidence,
                                        {self.catalog, self.panel + "::operator_button"}, self.routes, self.links, {"runs": [self.run]},
                                        self.reasons)

    def test_expanding_target_links_preserves_the_native_handler_registry(self):
        review = self.reconcile()
        self.assertEqual(self.reasons, [])
        authority = review["sources"][self.source["source_id"]]["authority"]
        self.assertEqual(authority["operator_only"], ["operator_button"])
        self.assertEqual(authority["reviewable"], ["button"])
        self.assertEqual(len(authority["additional_cases"]), 3)
        self.assertEqual(authority["guard"], "geist-authority")
        self.assertEqual(authority["log_sha256"], self.run["log_sha256"])

    def test_missing_project_menu_proof_blocks_operator_credit(self):
        self.run["cases"].pop("geist::coverage_tests::voice_tests::project_grants_and_coding_preferences_stay_local_including_the_open_menu")
        self.reconcile()
        self.assertNotIn("authority", self.record)
        self.assertIn("Missing the mounted Fiote operator-only refusal case", self.reasons)

    def test_private_case_cannot_replace_a_missing_mounted_activation_pair(self):
        self.evidence["key"]["direct_positive_and_negative"] = False
        review = self.reconcile()
        self.assertEqual(review["sources"], {})
        self.assertEqual(review["awaiting_owner_pair"]["key"],
                         [dict(source=self.source["source_id"], member="look::make_button")])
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


class PreparationControls(unittest.TestCase):
    def test_preparation_buttons_keep_the_private_catalogue_guard(self):
        file = Path(__file__).resolve().parents[2] / "crates/interface/tests/geist-source-routes.json"
        entries = {row["at"]: row for row in API["source_routes"](API["load"](file))}
        for module in ("spaces", "sync"):
            site = f"interface/src/geist/{module}.rs::mount#0"
            link = entries[site]["targets"]["look::text_button"]
            self.assertEqual((link["family"], link["member"]), ("controls", "activate"))
            self.assertIn("controls/src/look.rs::text_button", link["via"])
            self.assertIn("interface/src/geist/control.rs::catalog", link["via"])


class PhysicalPanel(unittest.TestCase):
    def setUp(self):
        panel = "interface/src/canvas_host/physical/panel.rs"
        file = Path(__file__).resolve().parents[2] / "crates/interface/tests/geist-source-routes.json"
        entries = API["source_routes"](API["load"](file))
        self.reviewed = {int(record["at"].split("#")[-1]): record for record in entries
                         if record["at"].startswith(panel + "::open#")}
        self.routes = {"controls": {"handlers": {panel: ["open"]}}}
        name = "physical_credentials_capture_and_external_requests_stay_with_the_operator"
        self.links = {"case_sources": {"interface/src/geist/coverage_tests/physical_tests.rs": [name]}}
        self.run = dict(case="test-interface-lince_interface", outcome="pass", log_sha256="c" * 64,
                        cases={"geist::coverage_tests::physical_tests::" + name: "ok"})

    def reconcile(self):
        API["bind_physical_authority"](self.reviewed, self.routes, self.links, {"runs": [self.run]})

    def test_shared_capture_loop_does_not_certify_a_permission_grant(self):
        self.reconcile()
        permissions = self.reviewed[2]["authority"]
        self.assertEqual(permissions["operator_only"], ["Connect", "Enable capture"])
        self.assertEqual(permissions["reviewable"], ["Disconnect", "Disable capture"])
        self.assertEqual(permissions["log_sha256"], self.run["log_sha256"])
        for site in (1, 3, 4, 5, 7, 8, 10, 11, 12, 14, 16, 18):
            self.assertIs(self.reviewed[site]["authority"]["delegable"], False)
        for site in (0, 6, 9, 13, 15, 17):
            self.assertNotIn("authority", self.reviewed[site])

    def test_activation_pair_without_the_operator_refusals_is_insufficient(self):
        self.run["cases"].clear()
        with self.assertRaisesRegex(ValueError, "operator-only refusal"):
            self.reconcile()

    def test_missing_credential_guard_or_source_blocks_the_panel(self):
        self.reviewed[10]["targets"]["look::button"]["via"] = []
        with self.assertRaisesRegex(ValueError, "catalogue guard"):
            self.reconcile()
        self.assertFalse(any("authority" in row for row in self.reviewed.values()))
        del self.reviewed[10]
        with self.assertRaisesRegex(ValueError, "reviewed Physical Workspace panel"):
            self.reconcile()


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

    def test_uninhabited_type_cannot_become_an_operation(self):
        self.entry.update(members=[])
        self.review.update(members=[], role="uninhabited", parents=[])
        self.assertEqual(self.check()["parent_keys"], [])
        self.entry.update(members=[dict(symbol="Start")])
        self.review.update(members=["Start"])
        with self.assertRaises(ValueError):
            self.check()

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
