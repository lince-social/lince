"""Generate the required source perimeter before Cargo and reconcile after CI.

No counts from file names, number of templates, or numbers of Rust tests.
Whole-product syntax candidates are retained apart from the native operation
denominator until their owner establishes the semantic operation or alias.
"""
from collections import Counter, defaultdict
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib


TARGET = Path("target")
OUT = TARGET / "geist-actions"
PLAN = TARGET / "geist-source-plan.json"
SYNTAX = TARGET / "geist-syntax.jsonl"


def git(*args):
    return subprocess.check_output(["git", *args])


def save(path, obj):
    path.write_text(json.dumps(obj, sort_keys=True, indent=2, allow_nan=False) + "\n")


def load(path):
    return json.loads(path.read_bytes()) if path.is_file() else {}


def lines(path):
    if path.is_file():
        with path.open() as source:
            for row in source:
                yield json.loads(row)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def source_routes(review):
    # Aliases are package-local, named links to independently pinned cases.
    # The full syntax fingerprint and the exact member set still belong to
    # each individual declaration, including every repeated button site.
    aliases = review["links"]
    used = set()
    for record in review["sources"]:
        resolved = {}
        for symbol, names in record["targets"].items():
            if isinstance(names, str):
                used.add(names)
                resolved[symbol] = aliases[names]
                continue
            # Some native gestures dispatch different operations depending on
            # the validated form (e.g. add or retract an assignment). Require
            # evidence for every concrete route in the reviewed list.
            if (not isinstance(names, list) or len(names) < 2
                    or not all(isinstance(n, str) and n in aliases for n in names)):
                raise ValueError(f"Invalid route list for {record['at']} {symbol}")
            routes = [aliases[n] for n in names]
            if len({m.get("operation") for m in routes if m.get("operation")}) != len(routes):
                raise ValueError(f"Missing or repeated operation for {record['at']} {symbol}")
            used.update(names)
            resolved[symbol] = routes
        yield dict(record, targets=resolved)
    if used != set(aliases):
        raise ValueError("Unused source links in " + str(sorted(set(aliases) - used)))
    # The syntax scan deliberately includes enums such as timer outcomes,
    # display protocol packets and settings of a command. Preserve their
    # pinned declaration and consumer without inventing a new invocation.
    for item in review.get("supporting_types", []):
        yield {"source": item["source"], "at": item["at"], "supporting": item}


def target_routes(targets):
    for member, choices in targets.items():
        for mapping in choices if isinstance(choices, list) else (choices,):
            yield member, mapping


def classify_supporting_type(source, record, functions, operations):
    """Reconcile one explicitly reviewed type. Never supplies an action receipt."""
    if source["kind"] != "family" or source["mapped"]:
        raise ValueError("Only an unmapped enum may describe a supporting type")
    item = record["supporting"]
    fields = {"source", "at", "role", "members", "via", "reason", "parents"}
    if (set(item) != fields or item["source"] != source["source_id"]
            or item["at"] != source["file"] + "::" + source["symbol"]):
        raise ValueError("Supporting type is not bound to its syntax and file")
    members = [m["symbol"] for m in source["members"]]
    # A zero-variant enum cannot produce an action. Adding even one variant
    # invalidates this classification and requires a new review.
    if ((not members) != (item["role"] == "uninhabited")
            or item["members"] != members or len(members) != len(set(members))):
        raise ValueError("Missing, duplicate or changed enum arm")
    if item["role"] not in {"payload", "parameter", "outcome", "internal protocol", "device input", "uninhabited"}:
        raise ValueError("Unknown supporting role")
    via = item["via"]
    if (not isinstance(via, list) or not via or not set(via).issubset(functions)
            or not isinstance(item["reason"], str) or not item["reason"].strip()):
        raise ValueError("Missing producer, consumer or rationale")
    parents = item["parents"]
    if item["role"] == "uninhabited" and parents != []:
        raise ValueError("An uninhabited type cannot supply operation evidence")
    if not isinstance(parents, list) or (item["role"] == "parameter" and not parents):
        raise ValueError("An editable parameter needs its controlling operation")
    resolved = []
    for parent in parents:
        if not isinstance(parent, list) or len(parent) != 2:
            raise ValueError("Expected a family and declaration for each parent")
        matches = operations.get(tuple(parent), [])
        if len(matches) != 1 or not matches[0]["source_linked"]:
            raise ValueError(f"Missing or ambiguous parent {parent}")
        resolved.append(matches[0]["key"])
    if len(set(resolved)) != len(resolved):
        raise ValueError("Repeated parent operation")
    return dict(item, parent_keys=resolved)


def device_transport(source, mapping):
    # syn also sees libinput reads and Wayland protocol writes named button.
    # They never create Content controls. Restrict this distinction to the
    # actual protocol call sites. A new site always needs its own review.
    methods = {
        "compositor/src/bin/virtual-pointer.rs": {"main"},
        "compositor/src/seat.rs": {"pointer_button", "pointer_taken"},
        "compositor/src/tablet.rs": {"tablet_tool_button"},
        "host-drm/src/input/libinput.rs": {"convert", "tablet"},
        "host-drm/src/input/mod.rs": {"handle"},
    }
    return (source["kind"] == "control" and source["symbol"] == "button"
            and source["source"] in methods.get(source["file"], set())
            and mapping.get("transport") == "raw pointer button"
            and mapping["via"] == [source["file"] + "::" + source["source"]]
            and not {"operation", "cases", "handler"}.intersection(mapping))


def bind_fiote_authority(reviewed, routes, links, suite):
    """A working ordinary button must not certify access to a private one."""
    panel = "fiote-castle/src/session.rs"
    # Both button paths now install handlers through plain. Verify the
    # operator path separately from ordinary activation, including menus.
    aliases = [item for item in reviewed.values() if item["at"] == panel + "::plain#3"]
    if len(aliases) != 1:
        raise ValueError("Missing the reviewed Fiote operator button")
    mapping = aliases[0]["targets"].get("look::make_button")
    handlers = routes.get("controls", {}).get("handlers", {})
    if (not isinstance(mapping, dict) or mapping.get("family") != "controls"
            or mapping.get("member") != "activate"
            or "operator_button" not in handlers.get(panel, [])
            or panel + "::operator_button" not in mapping.get("via", [])
            or "interface/src/geist/control.rs::catalog" not in mapping.get("via", [])):
        raise ValueError("The Fiote operator button must retain its private catalogue guard")
    proof = operator_proof("Fiote", "voice_tests",
                           "private_fiote_tokens_decisions_and_confirmations_deny_even_stale_controls",
                           links, suite)
    extra = [operator_proof("Fiote", "voice_tests", name, links, suite) for name in (
        "project_grants_and_coding_preferences_stay_local_including_the_open_menu",
        "fiote_chat_only_is_a_personal_choice_in_a_narrow_new_thread",
        "all_nine_voice_actions_need_a_separate_local_choice_and_review",
    )]
    aliases[0]["authority"] = dict(operator_only=["operator_button"], reviewable=["button"],
                                   additional_cases=extra, **proof)


def operator_proof(owner, module, name, links, suite):
    file = f"interface/src/geist/coverage_tests/{module}.rs"
    case = f"geist::coverage_tests::{module}::{name}"
    program = "test-interface-lince_interface"
    runs = [run for run in suite.get("runs", []) if run["case"] == program]
    if (name not in links.get("case_sources", {}).get(file, [])
            or len(runs) != 1 or runs[0].get("outcome") != "pass"
            or runs[0].get("cases", {}).get(case) != "ok"
            or not re.fullmatch("[0-9a-f]{64}", runs[0].get("log_sha256", ""))):
        raise ValueError(f"Missing the mounted {owner} operator-only refusal case")
    return dict(guard="geist-authority", case=case, program=program,
                source=file, log_sha256=runs[0]["log_sha256"])


def bind_physical_authority(reviewed, routes, links, suite):
    # Reconcile the reviewed syntax and the real mounted test. One loop
    # emits both permission-granting and stop buttons from the same site.
    panel = "interface/src/canvas_host/physical/panel.rs"
    prefix = panel + "::open#"
    sites = [item for item in reviewed.values() if item["at"].startswith(prefix)]
    by_site = {item["at"]: item for item in sites}
    handlers = routes.get("controls", {}).get("handlers", {})
    if (len(sites) != 19 or set(by_site) != {prefix + str(n) for n in range(19)}
            or "open" not in handlers.get(panel, [])):
        raise ValueError("Missing the reviewed Physical Workspace panel")
    proof = operator_proof("Physical Workspace", "physical_tests",
                           "physical_credentials_capture_and_external_requests_stay_with_the_operator",
                           links, suite)
    protected = (1, 2, 3, 4, 5, 7, 8, 10, 11, 12, 14, 16, 18)
    for n in protected:
        mapping = by_site[prefix + str(n)]["targets"].get("look::button")
        if (not isinstance(mapping, dict) or mapping.get("family") != "controls"
                or mapping.get("member") != "activate"
                or "interface/src/geist/control.rs::catalog" not in mapping.get("via", [])):
            raise ValueError(f"Missing Physical Workspace catalogue guard at site {n}")
    for n in protected:
        item = by_site[prefix + str(n)]
        if n == 2:
            item["authority"] = dict(operator_only=["Connect", "Enable capture"],
                                     reviewable=["Disconnect", "Disable capture"], **proof)
        else:
            item["authority"] = dict(delegable=False, **proof)


def revision():
    expected = os.environ["GITHUB_SHA"]
    if not re.fullmatch("[a-f0-9]{40}", expected) or git("rev-parse", "HEAD").decode().strip() != expected:
        raise ValueError("Source audit requires exactly the workflow revision")
    return expected


def test_module(relative):
    # Apply the same convention to a test module and its child modules.
    # Fake fixture.button lookups below coverage_tests.rs have no UI owner.
    parts = (*relative.parts[:-1], relative.stem)
    return any(part in {"tests", "test", "benches"} or part.endswith("_tests")
               for part in parts)


def check_standalone(name, package, locked):
    # A library with no product caller has no additional command surface.
    # Cargo.lock resolves renamed and platform-specific dependencies too.
    consumers = {p["name"] for p in locked
                 if any(dep.split()[0] == name for dep in p.get("dependencies", ()))}
    targets = package["entry_points"]
    if (not any(p["name"] == name for p in locked) or consumers
            or len(targets) != 1 or not targets[0].endswith("/lib.rs")):
        raise ValueError(f"Review live {name} operations for consumers {sorted(consumers)} and targets {targets}")


def plan():
    root = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]
    packages = {}
    files = {}
    source_hashes = {}
    head = revision()
    for member in root["members"]:
        for path in sorted(Path(".").glob(member)):
            config = tomllib.loads((path / "Cargo.toml").read_text())
            name = config["package"]["name"]
            if name in packages:
                raise ValueError(f"Duplicate package {name}")
            subroot = path.relative_to("crates").as_posix()
            targets = [path / "src/main.rs", path / "src/lib.rs"]
            targets.extend((path / "src/bin").glob("*.rs"))
            targets.extend((path / "src/bin").glob("*/main.rs"))
            targets.extend(path / binary["path"] for binary in config.get("bin", []) if "path" in binary)
            if "path" in config.get("lib", {}):
                targets.append(path / config["lib"]["path"])
            package = dict(root=subroot, manifest=(path / "Cargo.toml").as_posix(),
                           features=config.get("features", {}),
                           platforms=sorted(config.get("target", {})),
                           entry_points=sorted({p.as_posix() for p in targets if p.is_file()}),
                           dependencies=sorted(config.get("dependencies", {})))
            review = path / "tests/geist-source-routes.json"
            if review.is_file():
                if load(review).get("standalone_protocol"):
                    check_standalone(name, package, tomllib.loads(Path("Cargo.lock").read_text())["package"])
                    package["standalone_protocol"] = True
                package.update(review=review.as_posix(), review_sha256=sha(review.read_bytes()))
            packages[name] = package
            # Inventory production code, including disabled targets. Keep test
            # bodies out of both the source and registration denominators.
            for source in sorted((path / "src").rglob("*.rs")):
                relative = source.relative_to(path / "src")
                if test_module(relative):
                    continue
                if source.is_symlink() or source.resolve() != source.absolute():
                    raise ValueError(f"Unreviewed source redirect {source}")
                key = source.relative_to("crates").as_posix()
                if key in files:
                    raise ValueError(f"Multiple packages claim {key}")
                files[key] = name
                source_hashes[key] = sha(source.read_bytes())
    if not files or not packages:
        raise ValueError("Missing workspace source declarations")
    changes = git("diff", "--binary", "HEAD", "--", "Cargo.toml", "Cargo.lock", "crates", ".github")
    save(PLAN, dict(revision=head, packages=packages, files=sorted(files), ownership=files, source_hashes=source_hashes,
                    changes=dict(patch_sha256=sha(changes),
                                 paths=git("diff","--name-only","HEAD").decode().splitlines(),
                                 untracked=git("ls-files","--others","--exclude-standard","--",
                                               "Cargo.toml","Cargo.lock","crates",".github").decode().splitlines())))


def syntax_key(package, path, content, entry):
    declaration = {k: v for k, v in entry.items() if k != "mapped"}
    return sha(json.dumps([package, path, content, declaration], sort_keys=True).encode())


def changes():
    """Early review feedback only. The joined product still requires exact owner receipts."""
    head = revision()
    perimeter = load(PLAN)
    if perimeter["revision"] != head:
        raise ValueError("Stale source plan")
    signatures = {}
    pending = {}
    functions = set()
    with SYNTAX.open() as stream:
        for row in map(json.loads, stream):
            path = row["file"]
            functions.update(path + "::" + name for name in row["functions"])
            owner = perimeter["ownership"][path]
            digest = perimeter["source_hashes"][path]
            for entry in row["candidates"]:
                if entry["kind"] not in {"control", "family"} or entry["mapped"]:
                    continue
                key = syntax_key(owner, path, digest, entry)
                at = path + "::" + (entry["source"] + "#" + str(entry["ordinal"])
                                     if entry["kind"] == "control" else entry["symbol"])
                pending[key] = {"at": at, "symbol": entry["symbol"], "kind": entry["kind"]}
                signatures.setdefault(at, []).append(key)
    stale = []
    missing_handlers = []
    for package in perimeter["packages"].values():
        if "review" not in package:
            continue
        for record in source_routes(load(Path(package["review"]))):
            at, digest = record["at"], record["source"]
            if digest not in signatures.get(at, []) or pending.pop(digest, None) is None:
                stale.append({"at": at, "old": digest, "candidates": signatures.get(at, [])})
            targets = [r for _, r in target_routes(record.get("targets", {}))]
            if "supporting" in record:
                targets.append(record["supporting"])
            for target in targets:
                for via in set(target["via"]) - functions:
                    missing_handlers.append({"at": at, "via": via})
    save(TARGET / "geist-source-changes.json", dict(revision=head, stale=stale,
         missing_handlers=missing_handlers, unreviewed=pending))
    print(f"Source review needs {len(stale)} updates and {len(missing_handlers)} handler links. "
          f"{len(pending)} candidates still need review or owner registration.")


def reconcile_sources(linked_candidates, identities, actual, functions, native_routes, links, suite, reasons):
    # Each optional package review identifies its source by the fingerprint
    # above, and supplies targets for every source member or the single
    # control site. No wildcard, implied sibling or family-wide fallback.
    reviewed = {}
    supporting = {}
    parents = defaultdict(list)
    for native in identities.values():
        parents[native["family"], native["declaration"]].append(native)
    non_controls = []
    missing_proof = {}
    for source, record in linked_candidates:
        source_id = source["source_id"]
        if "supporting" in record:
            try:
                detail = classify_supporting_type(source, record, functions, parents)
            except (KeyError, TypeError, ValueError) as exc:
                reasons.append(f"invalid supporting type {record['at']}: {exc}")
                continue
            # Independent invocations retain the unmodified positive/negative
            # tests below. Private outcomes never count towards that numerator.
            missing = [key for key in detail["parent_keys"]
                       if actual.get(key, {}).get("direct_positive_and_negative") is not True]
            if missing:
                for key in missing:
                    missing_proof.setdefault(key, []).append(dict(source=source_id,
                                                                  member=source["symbol"]))
            else:
                supporting[source_id] = detail
            continue
        expected_members = {m["symbol"] for m in source.get("members", [source])}
        targets = record.get("targets", {})
        if targets.keys()!=expected_members or not expected_members:
            reasons.append(f"incomplete source review {source_id}")
            continue
        # Multiple arms of one source type may share a transport envelope.
        # Each such arm needs its own observed dispatch and refusal.
        target_links = list(target_routes(targets))
        multiplex = Counter(mapping.get("operation") for _, mapping in target_links)
        valid = True
        for member, mapping in target_links:
            via = mapping.get("via")
            if (not isinstance(via, list) or not via or not set(via).issubset(functions)
                    or not mapping.get("reason")):
                reasons.append(f"missing source handler for {record['at']} {member}")
                valid = False
                continue
            if device_transport(source, mapping):
                non_controls.append(source_id)
                continue
            key = mapping.get("operation")
            native = identities.get(key,{})
            links_to_owner = {item["handler"] for item in native.get("routes",[]) if item["linked"]}
            if (not native or mapping.get("handler") not in links_to_owner
                    or mapping.get("family") != native.get("family")
                    or mapping.get("member") != native.get("declaration")
                    or not mapping.get("cases") or mapping["cases"] != native.get("expected_cases")):
                reasons.append(f"invalid native link for {record['at']} {member}")
                valid = False
            elif actual.get(key,{}).get("direct_positive_and_negative") is not True:
                missing_proof.setdefault(key, []).append(dict(source=source_id, member=member))
                valid = False
            elif multiplex[key] > 1:
                observations = actual[key].get("observations") or {}
                arms = (observations.get("evidence") or {}).get("operations", {})
                arm = arms.get(member, {})
                if not (re.fullmatch("[0-9a-f]{64}", arm.get("digest", ""))
                        and isinstance(arm.get("refusal"), str) and arm["refusal"].strip()):
                    missing_proof.setdefault(key, []).append(dict(source=source_id, member=member))
                    valid = False
        if valid:
            reviewed[source_id] = record
    try:
        bind_fiote_authority(reviewed, native_routes, links, suite)
    except ValueError as exc:
        reasons.append(str(exc))
    return dict(sources=reviewed, supporting_types=supporting,
                raw_device_calls=non_controls, awaiting_owner_pair=missing_proof)


def report():
    OUT.mkdir(exist_ok=True, parents=True)
    head = revision()
    perimeter = load(PLAN)
    coverage = load(OUT / "coverage.json")
    suite = load(OUT / "report.json")
    routes = load(OUT / "native-routes.json")
    links = load(OUT / "native-links.json")
    inventory = coverage.get("implementation", {})
    source_files = set()
    unknown = []
    control_sites = []
    pending_owners = []
    reasons = []
    expected = set(perimeter.get("files", []))
    if not expected or perimeter.get("revision") != head:
        reasons.append("missing or stale package manifest")
    if not inventory or inventory.get("revision") != head or suite.get("revision") != head:
        reasons.append("missing or stale implementation report")
    # Availability belongs to a deployment. Keep a disconnected headless
    # owner visible there. Resolve its missing schema only by mounting that
    # specific owner in a second host with the identical source inventory.
    primary = coverage.get("families", {})
    checked = dict(primary)
    attached = load(OUT / "desktop-cases.json").get("coverage", {})
    attached_summary = suite.get("attached_native", {})
    matched_clients = {}
    if (attached_summary.get("verified") is not True
            or attached_summary.get("revision") != head
            or attached.get("implementation", {}).get("revision") != head
            or attached_summary.get("inventory") != coverage.get("inventory")
            or attached.get("inventory") != coverage.get("inventory")
            or attached.get("declared") != coverage.get("declared")
            or attached.get("families", {}).keys() != primary.keys()
            or attached.get("unclassified")
            or not all(attached.get("deployments", {}).get(name) == "available"
                       for name in ("desktop", "design"))):
        reasons.append("missing, stale or unclassified attached owner report")
    else:
        for family, initial in primary.items():
            if initial["owner"] not in {"desktop", "design"}:
                continue
            mounted = attached["families"][family]
            if (any(mounted.get(k) != initial.get(k) for k in ("owner", "version", "source"))
                    or len(mounted.get("declared", [])) != len(initial.get("declared", []))):
                reasons.append(f"attached owner declaration changed for {family}")
                continue
            matched_clients[family] = dict(headless=initial["status"], mounted=mounted["status"])
            if initial["status"] == "unavailable":
                checked[family] = mounted
            elif mounted["status"] != "described":
                reasons.append(f"attached owner disagreement for {family}")
    if not routes or routes.keys() != coverage.get("families", {}).keys():
        reasons.append("missing or inconsistent native route table")
    def source_name(kind, file, scope, symbol):
        return (kind, file, tuple(scope), symbol)
    declarations = {}
    functions = set()
    for package, meta in perimeter.get("packages",{}).items():
        if "review" not in meta:
            continue
        review = Path(meta["review"])
        if not review.is_file() or review.is_symlink() or sha(review.read_bytes()) != meta["review_sha256"]:
            reasons.append(f"stale route review for {package}")
            continue
        for record in source_routes(load(review)):
            key = record["source"]
            if key in declarations or not re.fullmatch("[a-f0-9]{64}", key):
                reasons.append(f"ambiguous or invalid source route {package}")
                continue
            declarations[key] = (package, record)
    linked_candidates = []
    seen_candidates = set()
    # Only the subsystem can turn an unresolved candidate into a non-operation
    # or owner alias. Record supporting details even on incomplete runs.
    with (OUT / "source-candidates.jsonl").open("w") as raw:
        for row in lines(SYNTAX):
            path = row["file"]
            if path in source_files or path not in expected or row.get("revision") != head:
                reasons.append(f"duplicate, unknown or stale syntax result {path}")
            source_files.add(path)
            functions.update(path + "::" + name for name in row.get("functions", []))
            if row.get("error"):
                reasons.append(f"could not classify {path}")
            package = perimeter.get("ownership", {}).get(path)
            content = perimeter.get("source_hashes",{}).get(path)
            if path in expected and sha((Path("crates") / path).read_bytes())!=content:
                reasons.append(f"source changed after enumeration {path}")
            for entry in row["candidates"]:
                kind = entry["kind"]
                # Changing even one enum arm or declaration creates a fresh
                # identity. A new click site cannot inherit a sibling's proof.
                source_id = syntax_key(package, path, content, entry)
                if source_id in seen_candidates:
                    reasons.append(f"ambiguous source candidate {source_id}")
                seen_candidates.add(source_id)
                entry["source_id"] = source_id
                entry.update(file=path, package=package, revision=head)
                source = source_name(kind,path,entry["module"],entry["symbol"])
                if kind == "family":
                    entry["state"] = "source family" if entry["mapped"] else "requires classification"
                    if not entry["mapped"]:
                        unknown.append(dict(source=source_id, package=package, file=path, module=entry["module"],
                                            symbol=entry["symbol"], members=[m["symbol"] for m in entry["members"]]))
                    elif any(family not in routes for family in entry["mapped"]):
                        reasons.append(f"unavailable required source {source}")
                elif kind == "control":
                    entry["state"] = "control site, no independent proof of a semantic route"
                    entry["resolve"] = "desktop controls by current subject and part"
                    control_sites.append(dict(source=source_id, package=package, file=path, module=entry["module"],
                                              function=entry["source"], symbol=entry["symbol"],
                                              ordinal=entry["ordinal"]))
                elif kind == "owner":
                    owners = {desc["owner"] for desc in routes.values() if path in desc["handlers"]}
                    entry["state"] = "owner handler" if owners else "unclassified owner"
                    entry["owners"] = sorted(owners)
                    if not owners and path != "engine/src/geist/declaration.rs":
                        pending_owners.append(source)
                else:
                    entry["state"] = "compare against authorized runtime attachments"
                if source_id in declarations:
                    owner, record = declarations[source_id]
                    location = path + "::" + (entry["source"] + "#" + str(entry["ordinal"])
                                                if kind == "control" else entry["symbol"])
                    if (owner != package or kind not in {"control","family"} or entry["mapped"]
                            or record.get("at") != location):
                        reasons.append(f"source review does not match {source_id}")
                    else:
                        linked_candidates.append((entry, record))
                raw.write(json.dumps(entry,sort_keys=True) + "\n")
    for source_id in sorted(declarations.keys()-seen_candidates):
        reasons.append(f"stale source review {source_id}")
    if source_files != expected:
        reasons.append(f"{len(expected - source_files)} product sources missing in syntax audit")
    # A repeatable row has a unique semantic identity, distinct route IDs,
    # a declaration version and an exact profile. Deployment keys cannot be
    # reused by unrelated operations. Human aliases keep their own link.
    identities = {}
    deployments = {}
    by_scope = defaultdict(lambda: defaultdict(Counter))
    route_ids = set()
    for row in lines(OUT / "native-operations.jsonl"):
        key = row["key"]
        if key in identities or not row["deployments"] or not row["routes"]:
            reasons.append(f"duplicate or unreachable declaration {key}")
        if not row.get("source_linked"):
            reasons.append(f"unlinked handler {key}")
        identities[key] = row
        for scope in row["deployments"]:
            category = scope["client"] + "/" + scope["backend"]
            if scope["id"] in deployments:
                reasons.append(f"duplicate deployment {scope['id']}")
            deployments[scope["id"]] = key
            by_scope[category][row["owner"]]["declared"] += 1
        for route in row["routes"]:
            if route["id"] in route_ids or not route["linked"]:
                reasons.append(f"duplicate or unresolved native link {route['id']}")
            route_ids.add(route["id"])
            if sorted(route["clients"]) != sorted(d["id"] for d in row["deployments"]):
                reasons.append(f"deployment mismatch {route['id']}")
    if not identities or len(identities) != coverage.get("declared"):
        reasons.append("missing or empty native denominator")
    actual = {}
    for row in lines(OUT / "operation-evidence.jsonl"):
        key = row["identity"]
        if row["revision"] != head or key in actual or key not in identities:
            reasons.append(f"stale, duplicate or unknown fixture evidence {key}")
            continue
        actual[key] = row
    if actual.keys() != identities.keys():
        reasons.append("missing operation evidence")
    review = reconcile_sources(linked_candidates, identities, actual, functions, routes, links, suite, reasons)
    try:
        bind_physical_authority(review["sources"], routes, links, suite)
    except ValueError as exc:
        reasons.append(str(exc))
    save(OUT / "reviewed-sources.json", dict(revision=head, **review))
    reviewed = review["sources"]
    supporting = review["supporting_types"]
    unknown = [s for s in unknown if s["source"] not in reviewed and s["source"] not in supporting]
    control_sites = [s for s in control_sites if s["source"] not in reviewed]
    # A successful call may return a queued operation or a private proposal.
    # These counts prove only that the named boundary was reached. Never
    # substitute them for a case's independent state or receipt assertions.
    programs = {item["case"]: item for item in suite.get("runs", [])}
    observed = defaultdict(lambda: defaultdict(list))
    for path in sorted(OUT.glob("owner-receipts-*.jsonl")):
        program = path.stem.removeprefix("owner-receipts-").rsplit("-", 1)[0]
        if program not in programs:
            reasons.append(f"unattributed owner trace {path.name}")
            continue
        for receipt in lines(path):
            if (set(receipt) != {"key","boundary","returned_ok"} or receipt["key"] not in identities
                    or receipt["boundary"] not in {"read","check","apply"}
                    or not isinstance(receipt["returned_ok"], bool)):
                reasons.append(f"invalid owner trace {path.name}")
                continue
            observed[receipt["key"]][receipt["boundary"]].append({
                "program": program, "source": path.name,
                "outcome": programs[program].get("outcome"), "returned_ok": receipt["returned_ok"]})
    if not observed:
        reasons.append("missing opt-in owner observations")
    save(OUT / "owner-boundaries.json",dict(revision=head,observations=observed))
    unexercised = sorted(key for key in identities if actual.get(key, {}).get("direct_positive_and_negative") is not True)
    for category, owners in by_scope.items():
        report_scope = inventory.get("by_deployment", {}).get(category, {})
        if {name: fields["declared"] for name, fields in owners.items()} != report_scope.get("owners"):
            reasons.append(f"mismatched owner counts in {category}")
    if set(by_scope) != inventory.get("by_deployment", {}).keys():
        reasons.append("inconsistent deployments")
    # Keep package ownership and stage-to-code links so a missing path can
    # be investigated without reproducing a whole run.
    paths = defaultdict(list)
    for item in lines(OUT / "implementation-cases.jsonl"):
        for stage in sorted({c.get("stage") for c in item["cases"] if c.get("stage")}):
            paths[stage].append(dict(fixture=item["fixture"], family=item["family"],
                                     declaration=item["declaration"], operation=item["operation"],
                                     handler=item["handler"], functions=item["functions"], gaps=item["gaps"],
                                     cases=[c["case"] for c in item["cases"] if c.get("stage") == stage]))
    if not links or not paths:
        reasons.append("missing lifecycle or stage code paths")
    verified = None if not actual else len(identities) - len(unexercised)
    # A valid software run still has an incomplete native verdict when a
    # source has no classification, a declaration is stale, or no authority
    # and refusal pair reached the owner. A headless absence belongs to its
    # deployment. Neither a duplicate registration nor a schema is evidence.
    pending_families = {
        name: dict(owner=row.get("owner"), status=row.get("status"),
                   invalid=row.get("invalid"), additional=row.get("additional"),
                   duplicate=row.get("duplicate"), wrong_type=row.get("field_comparison",{}).get("wrongly_typed"))
        for name,row in checked.items()
        if row.get("status") != "described"
    }
    native_gaps = dict(
        unreviewed_owner=len(pending_owners), unreviewed_families=len(unknown),
        unreviewed_control_sites=len(control_sites), unresolved_owner_families=len(pending_families),
        unclassified_dynamic_owners=len(coverage.get("unclassified",[])),
        missing_owner_pair=len(unexercised),
    )
    native_complete = (not reasons and bool(identities) and verified == len(identities)
                       and not any(native_gaps.values()))
    status = dict(revision=head, source=inventory, working_changes=perimeter.get("changes"),
                  packages=perimeter.get("packages"), source_candidates="source-candidates.jsonl",
                  reviewed_sources="reviewed-sources.json", attached_owners=matched_clients,
                  supporting_type_counts=dict(Counter(v["role"] for v in supporting.values())),
                  source_routes="native-operations.jsonl", instances=coverage.get("extensions"),
                  owner_boundaries="owner-boundaries.json",
                  clients=inventory.get("by_deployment"), by_stage=paths, cases=links.get("case_sources"),
                  verdicts="operation-evidence.jsonl", current_authority=coverage.get("deployments"),
                  operations=len(identities) if identities else None, verified_fixture=verified,
                  verified_target_scene=None, unavailable_in_selected_model=None,
                  unreviewed_candidates=unknown, unexercised=unexercised, gaps=reasons,
                  unclassified_owners=pending_owners, unresolved_owner_families=pending_families,
                  unreviewed_controls=control_sites, native_gaps=native_gaps,
                  native_coverage_complete=native_complete,
                  complete=False, note="Software-only evidence cannot verify the selected target scene or physical devices.")
    save(OUT / "implementation.json",status)
    if "GITHUB_STEP_SUMMARY" in os.environ:
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
            print("### Native operation coverage",file=summary)
            print(coverage.get("summary","No source report was emitted."),file=summary)
            print(f"Direct fixtures with positive and refusal receipts covered {verified if verified is not None else 'an unknown number of'} operations.",file=summary)
            print(f"{len(unknown)} additional enum families need semantic review. The report keeps controls, owners and operation receipts separate.",file=summary)
            print(f"Strict native coverage {'passed' if native_complete else 'remains open'}.",file=summary)
    if reasons:
        raise ValueError(reasons[:12])


if __name__ == "__main__":
    if os.environ.get("GITHUB_ACTIONS") != "true":
        raise SystemExit("Run source reconciliation only in the isolated Actions checkout")
    {"plan":plan,"changes":changes,"report":report}[sys.argv[1]]()
