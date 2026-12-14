"""The ten Workspace 110 interaction sequences, independent of the recorder."""
import json
from pathlib import Path

root = Path(__file__).resolve().parent
recipes = json.loads((root / "controls.json").read_bytes())
specs = {}


def workflow(number, units, evidence, notes):
    def register(fn):
        specs[number] = (fn, units, evidence, notes)
        return fn
    return register


def q(s):
    return json.dumps(str(s), ensure_ascii=False)


def pick(name, ordinal=0, item=""):
    return q(name) + (f" #{ordinal}" if ordinal else "") + (f" in {q(item)}" if item else "")


def button(name, *where):
    return "click button " + pick(name, *where)


def wait(name, value=None, *where, role="label"):
    return f"wait for {role} " + pick(name, *where) + ("" if value is None else " value " + q(value))


def edit(name, value, *where, check=True):
    selector = pick(name, *where)
    a = ["click field " + selector, "key Ctrl+A", "key Backspace"]
    if value != "":
        a.append("type " + q(value))
    if check:
        a.append("expect field " + selector + " value " + q(value))
    return a


def lab(number):
    # Exercise the native open guard each time, including after the prior panel closed.
    return [f"camera {number * 4000} 0 zoom 1", 'wait gone group "Laboratory"',
            'emit "open-laboratory"', 'wait for button "Remove this Castle from the workspace"']


def close_lab():
    return [button("Remove this Castle from the workspace"),
            'wait gone button "Remove this Castle from the workspace"',
            'wait gone group "Laboratory"', "camera 0 0 zoom 1"]


def remove(item, count=1):
    a = []
    for remaining in range(count - 1, -1, -1):
        a.append(button("Remove", remaining + 1, item))
        a.append(f"wait for group {q(item)} count {remaining}" if remaining else "wait gone group " + q(item))
    return a


def recipe(name):
    return recipes[name].copy()


def workspaces():
    return ['edit on', 'wait for group "Edit panel"', button("Workspaces")]


def done():
    return [button("Done editing"), 'wait gone group "Edit panel"']


@workflow(5, "complete character inspections with a fresh 5-joint walker per pass",
          "Walk to 1 s, pose at 60 degrees, withhold S04, release two slots, continue to 1.5 s, reopen the edited pose and its one private anchored note.",
          "Walk the supplied character and Character detail alternate to identify fresh results. Each Character detail pass owns its own temporary pose and notes. It contains both low and high views. The separate supplied-room walk does not share the detail fixture.")
def character(n, args):
    a = lab(5)
    for _ in range(n):
        a += recipe("035-character-walk")
        a += recipe("042-character-detail")
        if not args.baseline:
            a += [wait("Reopened · same joint, anchor and pose · Walker sees the note · Inspector withheld")]
    return a + close_lab()


@workflow(6, "DRIVE route repairs and cross-probes on one B43 document",
          "Restore the top track, via and bottom track. D1 terminal 1 agrees across schematic, board and package. Check the current revision through the movement binding, housing, powered lamp and open return. Removing the last track invalidates the probe.",
          "B43 opens at revision 2 after unrouting. The first repair adds three segments and subsequent repairs restore the removed bottom track. The repaired revision is 3 + 2N. The unpatched baseline checks only terminals and wiring and is insufficient.")
def board(n, args):
    a = lab(6) + [button("Board routing"), wait("DRIVE · 3 terminals · 2 connections unrouted*"),
                  wait("Inspector · DRIVE · no copper")]
    for k in range(1, 3):
        a += [button("Route next segment"), wait(f"Routed segment {k} of 3.")]
    for k in range(n):
        rev = 5 + k * 2
        if k:
            a += [button("Undo segment"),
                  wait(f"DRIVE · 3 terminals · 2 connections unrouted · revision {rev-1} · islands: Q1 pin 2 + 2 copper | D1 pin 1 | J2 pin 1")]
        if not args.baseline:
            a += [button("Check routed lamp"), wait("Lamp unavailable · DRIVE is not routed")]
        a += [button("Route next segment"), wait(f"DRIVE · 3 terminals joined · routed · revision {rev}"),
              wait("Inspector · DRIVE · 2 tracks, 10.000 mm · 1 via · 17.696 mΩ in series · carries 0.999 A*"),
              button("Cross-select D1 pin 1"), wait("Schematic (20.000, 3.000) mm → D1 pin 1"),
              wait("Board (20.000, 10.000) mm, bottom → D1 pin 1"), wait("Package D1 pad 11 → D1 pin 1"),
              wait("D1 pin 1 · pad 11 · net DRIVE*")]
        if not args.baseline:
            a += [button("Check routed lamp"), wait(f"Revision {rev} · D1 and J2 on DRIVE · sensor high · lamp lit · open return dark · closed housing contains 30.000 × 14.000 × 1.600 mm board")]
    return a + close_lab()


@workflow(7, "complete enter, return, trial, relative placement, undo and camera journeys",
          "Enter both declared interiors, restore view 0, reject post-release inputs, move once in local X after turning 45 degrees, commit exactly one edit, preserve the second copy, undo and reopen. Follow the moving box both ways and release with the source and accepted pose unchanged.",
          "Interactive placement uses its temporary store. Trial and scale entry use bracket examples. Observe and Follow uses its own scratch showoff-observe store and simulated 120-frame paths. Camera restoration is read from Observe and Follow. Check keyboard focus at Possess Bracket assembly 1 after cancel and commit in the patched control.")
def explore(n, args):
    a = lab(7)
    for k in range(n):
        a += recipe("044-enter-and-return")
        a += recipe("048-object-trial")
        for step in recipe("047-possess-to-place"):
            for j in (2, 1, 0):
                step = step.replace(f"Store · {j} receipts", f"Store · {j+2*k} receipts")
            a.append(step.replace("possess-commit-1)", f"possess-commit-{k+1})"))
            if not args.baseline and step in (button("Cancel possession"), button("Commit placement")):
                a.append('expect button "Possess Bracket assembly 1" focused')
    a += close_lab() + workspaces() + [button("Observe and Follow"), button("Open the moving box and the lamp"),
          wait("Observe and Follow status", "Opened the moving box and the lamp: Fly at the room's start*")]
    for _ in range(n):
        a += [button("Follow the moving box"),
              wait("Observe and Follow status","Followed the moving box for 120 frames from behind and above at 1.47 m, turning with it: 120 camera moves*"),
              wait("Observe and Follow readout", "Looking: Follow · object-relative · Box*"),
              button("Follow it world-relative"),
              wait("Observe and Follow status","Followed it world-relative for 120 frames at 1.47 m: the camera's orientation held*"),
              button("Release and compare"),
              wait("Observe and Follow status", "Released: back to Fly at the view before. Source revision * unchanged; the box's accepted pose unchanged while its live pose moved *"),
              wait("Observe and Follow readout", "Looking: nothing · Fly*")]
    return a + [button("Close Observe and Follow")] + done()


def pair(title, x):
    return [f"camera {x+450} 0 zoom 0.8", "place " + q(title), "wait for group " + q(title),
            f"camera {x-450} 0 zoom 0.8", "place " + q(title), "wait for group " + q(title) + " count 2",
            f"camera {x} 0 zoom 0.8"]


@workflow(8, "edits per first occurrence of lamp action, hatch geometry and pulse origin",
          "The first lamp produces 200/400 lm. Its peer remains off. The first hatch publishes a private 650/675 mm width and 0.3/0.4 pulse X while its peer stays closed on the 600 mm template at 0.5. Both animations stop at the captured input.",
          "Place two hatches, then two lamps, in separate empty areas. Each pair contains two placements of the same store entry. Hold both GPU previews at a fixed time for rest checks. Do not retain these items in the next phase.")
def copies(n, args):
    hatch, lamp = "Editable hatch", "Lamp action binding"
    baseline = "Source oa.hatch.v1 · 600.0 × 800.0 mm · closed"
    frozen = "Showing the captured input."
    a = pair(hatch, 32000)
    for k in (1, 2):
        a += [button("Replay captured time", k), wait("Pulse status", frozen, k),
              wait("Hatch source", baseline, k), wait("Pulse origin X", "0.5", k, role="field")]
    for k in range(n):
        width, origin = (("650","0.3"), ("675","0.4"))[k % 2]
        private = f"Source hatch.* · {width}.0 × 800.0 mm · "
        a += edit("Width (mm)", width, 1) + [button("Publish dimensions", 1),
              wait("Hatch status", "Published 48 triangles.", 1), wait("Hatch source", private+"closed", 1),
              button("Open or close hatch", 1), wait("Hatch source", private+"open", 1),
              wait("Hatch source", baseline, 2), button("Open or close hatch", 1),
              wait("Hatch source", private+"closed", 1)]
        a += edit("Pulse origin X", origin, 1) + [button("Save pulse", 1),
              wait("Pulse status", "Curve saved.", 1), button("Replay captured time", 1),
              wait("Pulse status", frozen, 1), wait("Pulse origin X", origin, 1, role="field"),
              wait("Pulse status", frozen, 2), wait("Pulse origin X", "0.5", 2, role="field"),
              wait("Hatch source", baseline, 2)]
    a += remove(hatch, 2) + pair(lamp, 34000)
    for k in (1, 2):
        a += [wait("Lamp action status", "Lamp off · 0 lm", k)]
    for k in range(n):
        value, lumens = (("0.25", 200), ("0.5", 400))[k % 2]
        a += edit("Normalized action level (0–1)", value, 1) + [button("Invoke brightness action", 1),
              wait("Lamp action status", f"Lamp action · {lumens}.00 lm", 1),
              wait("Lamp action status", "Lamp off · 0 lm", 2)]
    return a + remove(lamp, 2) + ["camera 0 0 zoom 1"]


@workflow(9, "paired synthetic two-provider registration and restricted inspection passes",
          "Observe provider identities and independent format changes, metadata-only access, revocation, release and descriptor-only persistence. Frame 1 off, 31 on and 61 dim. The visitor inspects frame 31 on source 94001, with metadata only on source 94002. Revocation blocks both pending and new requests. Both providers and all decoded surfaces are released.",
          "Synthetic camera feeds uses in-memory wire and plugin producers. Local luma exercise creates independent fixtures, a scripted actor and native inference. No live devices, provider or network. Only the explicit synthetic controls are permitted.")
def observation(n, args):
    a = lab(9)
    for _ in range(n):
        a += [button("Synthetic camera feeds")] + recipe("094-camera-feeds")[1:]
        a += [button("Local luma exercise")] + recipe("095-frame-inspection")[1:]
        a += [wait("The owner answered, then a second inspection at once · * · frame references held 0")]
        if not args.baseline:
            a += [wait("Visitor · source 94001 frame 31 generation 1 · source 94002 metadata only"),
                  wait("Both feeds released · 0 frame references · 0 decoded surfaces")]
    return a + close_lab()


def scene(message):
    return wait("Scene document status", message)


def scene_begin(section):
    return workspaces() + [button("Scene document"), button(section)]


def scene_end(section):
    return [button("Close " + section.lower()), button("Close scene inspector")] + done()


def showoff_setup():
    return ['emit "open-laboratory"', button("Showoff workspace"), 'wait for group "Bracket"']


@workflow(1, "round trips and exact landmark placement edits",
          "Return from the orbit to the ball frame. Pick the point landmark in both views, move X between 40.125 and 40.25 nm, retain Y 25 nm and Z 0 nm. Reopen with the same selection and a true-size diameter of 1 nm in both views.",
          "Requires Showoff. Scale route follows the ball at display scale. Flat and spatial views opens its own model store on the same workspace. The point landmark is the same object across edits and reopens. The route and model use different source fixtures.")
def personal(n, args):
    a = workspaces() + [button("Scale route"), button("Travel inward to the ball"),
          wait("Scale route status", "Travelled inward to the ball*")]
    for _ in range(n):
        a += [button("Travel outward to the orbit"), wait("Scale route status", "Travelled outward to the orbit*"),
              wait("Scale route render unit", "Render unit: space frame*"),
              button("Travel inward to the ball"), wait("Scale route status", "Travelled inward to the ball*"),
              wait("Scale route render unit", "Render unit: ball frame*")]
    a += [button("Close scale route"), button("Scene document"), button("Flat and spatial views"),
          button("Open the specimen"),
          scene("Opened the specimen: a point fixture 1 nm across and two probes 20 fm apart, in a frame of nanometres."),
          wait("Point fixture in Specimen: at (40, 25, 0) nm")]
    for projection in ("Orthographic", "Perspective"):
        a += [button(projection+" view: pick Point fixture"),
              scene("Picked Point fixture in the " + projection.lower() + " view."),
              wait("Selected occurrence: Point fixture")]
    for k in range(n):
        x = ("40.125", "40.25")[k % 2]
        at = f"Point fixture in Specimen: at ({x}, 25, 0) nm"
        a += edit("X of Point fixture (nm)", x) + [button("Apply typed x"),
              scene("Moved the occurrence to the typed x. Its exact decimal is kept."), wait(at),
              button("Reopen the specimen"), scene("Reopened the specimen: Point fixture is still selected."),
              wait("Selected occurrence: Point fixture"), wait(at),
              wait("X of Point fixture (nm)", x, role="field")]
        for projection in ("Orthographic", "Perspective"):
            a += [wait(projection+" view draws Point fixture 1 nm across, within a thousandth of its 1 nm *"),
                  wait(projection+" view draws the selection, Point fixture, at *")]
    return a + scene_end("Flat and spatial views")


@workflow(2, "local editor and visitor lifecycles with disconnect, revoke, delayed requests and a lost-receipt replay",
          "Editor and visitor share the first placement. Restricted data stays out of the visitor projection. After ten offline edits, restore via ten operations and zero chunks. Revoke both identities and refuse their late requests. In a fresh lost-receipt exercise the same guest move produces only entry 2.",
          "Requires Showoff. Invoke only the local invitation exercise. Host the bracket assembly replaces the scratch demonstration folder. The lost-receipt replay starts another fresh local host with editor and guest. Reconnecting a revoked visitor is not exposed as a button.")
def sharing(n, args):
    a = scene_begin("Invite someone")
    source = recipe("010-invite")
    projected = source[source.index(button("Host the bracket assembly")):]
    for _ in range(n):
        a += projected
        a += [button("Host the bracket assembly"),
              scene("Hosting the bracket assembly privately. Restricted visitors are off."),
              button("Invite an editor"), scene("The editor joined with an invitation naming them."),
              button("Editor: bind a Record to Bracket assembly 1"),
              scene("The editor bound a Record to Bracket assembly 1. The visitor's projection does not show it."),
              button("Preflight a guest editor's entry"),
              scene("Preflighted the guest editor's entry. Ready: the full profile with live updates."),
              button("Join the guest within its budget"),
              scene("The guest joined with the full profile and live updates. Shown and transferred bytes agree within one chunk: *"),
              wait("Host: 1 entry · 2 sessions · visitors off · policy epoch 2 · revision *"),
              button("Guest: move, lose the receipt, reconnect and retry"),
              scene("The guest's move was applied once: its retry after reconnecting got the first receipt, entry 2."),
              wait("Host: 2 entries · 2 sessions · visitors off · policy epoch 2 · revision *"),
              wait("Editor: Bracket assembly 1 at X 0.1 m · Record bound · revision *")]
    return a + scene_end("Invite someone")


@workflow(3, "independent molecular export/reopen and scratch SQLite ledger recoveries",
          "After reordering the edited export, the C1 and O2 rows map to 2 and 1, bond order 2, N3 isotope 15. Receipt 5 survives a SQLite pool close and reopen. Retry fulfills 7 kg once, keeps 13 kg reserved and all five revisions balanced.",
          "Use Scratch inventory, never the live Inventory ledger. Each pass creates its own temporary SQLite ledger, independent of the concurrent million-posting profile. The molecular revision is verified by source contents. The baseline retries without reopening the pool.")
def operations(n, args):
    a = lab(3)
    for _ in range(n):
        a += recipe("049-molecule-structure")
        a += [button("Scratch inventory")] + recipe("104-inventory-ledger")[1:]
        if not args.baseline:
            a += [wait("Reopened the ledger · recovered delivery receipt at revision 5")]
        a += [wait("Delivered 7 of 20 kg reserved from the batch · revision 5 · retried: a replay of revision 5 · reserved 13 kg · fulfilled 7 kg")]
    return a + close_lab()


@workflow(4, "scripted delegation, manual continuation, receipt checks, and pinned-input round trips",
          "A scripted Fiote creates bracket copy 3 at X 0.25 m. Reopen, disconnect, move that copy by hand to X 0.35 m and reopen both attributed receipts. The pinned HUD field takes keyboard focus, submits Part 3 via Enter and restores the surface focus on exit. The board log and delegation log are checked separately against the edits each accepted after reopening.",
          "Requires Showoff. Select Open the delegation example under Local exercise with scripted answers, never the live provider. Delegation and Second presentation currently have different source documents. Observe both independently. These controls alone cannot prove that the pinned HUD displayed the delegated bracket.")
def delegated(n, args):
    a = scene_begin("Delegated edit")
    copy = "Entry 1 · Fiote for Local operator · created Bracket assembly 3"
    manual = "Entry 2 · Local operator · moved Bracket assembly 3"
    for _ in range(n):
        a += [button("Open the delegation example"),
              scene("Delegated Bracket assembly 1 to Fiote: 3 edits from this revision."),
              wait("Fiote's provider: scripted Actor, connected"),
              button("Ask Fiote to place a copy of Bracket assembly 1"),
              scene("Asked Fiote: place a copy of Bracket assembly 1. The native controls stay usable while it answers."),
              button("Deliver Fiote's answer"),
              scene("Fiote's edit was accepted: created Bracket assembly 3."),
              wait("Bracket assembly 3 · X 0.25 m · in scope"), wait(copy),
              button("Save and reopen the delegation example"),
              scene("Reopened the delegation example: 1 receipt, the delegation and undo kept."),
              wait(copy), wait("Bracket assembly 3 · X 0.25 m · in scope"),
              button("Disconnect Fiote's provider"),
              scene("Fiote's provider is absent. The native controls still work."),
              button("Move Bracket assembly 3 by hand"), scene("Moved Bracket assembly 3 by hand."),
              wait("Bracket assembly 3 · X 0.35 m · in scope"), wait(manual),
              button("Save and reopen the delegation example"),
              scene("Reopened the delegation example: 2 receipts, the delegation and undo kept."),
              wait(copy), wait(manual), wait("Bracket assembly 3 · X 0.35 m · in scope"),
              wait("Fiote's provider: absent")]
    a += [button("Close delegated edit"), button("Second presentation")]
    for _ in range(n):
        a += [button("Open the parts board"),
              scene("Opened the parts board on the one store, presented on a surface anchored to Part 1."),
              button("Pin the HUD"), scene("Pinned the HUD: a second presentation of the same content."),
              button("Surface: select Part 2"), scene("The surface selected Part 2."),
              button("HUD: select Part 3"), scene("The HUD selected Part 3."),
              wait("Surface focus: Part 2"), wait("HUD focus: Part 3"),
              button("Give input to the HUD"), scene("Input goes to the HUD.")]
        a += ['wait for field "HUD · x of Part 3 (m)" focused',
              'key Ctrl+A', 'key Backspace', 'type "0.75"',
              'expect field "HUD · x of Part 3 (m)" value "0.75"', 'key Enter',
              scene("Typed on the HUD: Part 3 is at x = 0.75 m."),
              wait("HUD reads revision 1 of the content"), wait("Surface reads revision 1 of the content"),
              wait("2 presentations lease the draw product of revision 1: one product, no copy."),
              button("Reopen the parts board"),
              scene("Reopened the parts board: the surface and the HUD are open where they were."),
              wait("HUD focus: Part 3"), wait("Surface focus: Part 2"), wait("Input goes to the HUD."),
              wait("Parts board: 4 placements · revision 1 · *"),
              wait("HUD · x of Part 3 (m)", "0.75", role="field"),
              button("Close the HUD"), scene("Closed the HUD. The surface keeps its lease."),
              wait("Input goes to the surface."), 'wait for field "Surface · x of Part 2 (m)" focused',
              button("Close the surface"),
              scene("Closed the surface. No presentation remains: its lease was released after its last frame; the content is untouched."),
              wait("No presentation leases the content's draw product.")]
    return a + scene_end("Second presentation")


def package_path(label, path):
    return edit(label, path, check=False) + [wait(label, path.replace("{home}","*"), role="field")]


def place_tool(name, x, args):
    a = [f"camera {x} 0 zoom 1"]
    if not args.reuse_place:
        a += ["place " + q(name)]
    return a + ["wait for group " + q(name)]


def compact(x):
    return json.dumps(x, separators=(",",":"))


@workflow(10, "distinct triangles in one accepted appearance replacement",
          "Fit four controls and verify an independent point. Clip N candidate faces, mask one splat and keep the floor mount. Extract two credited crossing brackets, place shared and editable copies, modify only the latter, reopen with four placements and both credits.",
          "Seed {home}/East and {home}/West exactly as the offline placement test. The measurement, region form and package operations are independent controls. Their sources are not passed automatically. The package operations have fixed size. Scale applies to the replacement geometry. Use --reuse-place after a retained profile and --suffix for fresh output names. On a separate offline reopen, hide original packages before checking the edited output.")
def place_data(n, args):
    registration, region, fragment = "Measured registration", "Replace a place region", "Move a place fragment"
    a = place_tool(registration, 40000, args)
    a += edit("Source model and local frame", "West") + edit("Target frame (metres)", "East")
    a += [button("Register model"), wait("Place result", "Estimated West → East · 2.00000000 m/unit*Fit residuals (m) [*]*Leave one out (m) [Ok(*), Ok(*), Ok(*), Ok(*)]*Independent residuals (m) [*e-1*]*Predicted position RMS (m) [0.0479814779*]", 0, registration)]
    a += place_tool(region, 42000, args)
    accepted = [{"id":"base","purpose":"appearance","faces":[[[-3,-2,0],[3,-2,0],[0,3,0]]],
                 "splats":[[0,0,0],[2,0,0]]},
                {"id":"floor","purpose":"support","faces":[[[-3,-2,0],[3,-2,0],[0,3,0]]],"mount":"bench"}]
    faces = []
    for i in range(n):
        x, y = -9 + (i % 10)*2, -9 + (i // 10)*2
        faces.append([[x/10,y/10,1],[(x+1)/10,y/10,1],[x/10,(y+1)/10,1]])
    candidate = [{"id":"West","purpose":"appearance","faces":faces}]
    a += edit("Accepted products", compact(accepted)) + edit("Undo checkpoint", "null")
    a += edit("Candidate products", compact(candidate))
    result = f'3 products, {7+n} clipped faces and 1 masked centres.*Before *mounts [("floor", "bench")]. After *mounts [("floor", "bench")].'
    a += [button("Preview region"), wait("Place result", result, 0, region),
          wait("Accepted products", compact(accepted), role="field"),
          button("Commit region"), wait("Candidate products", "[]", role="field"),
          wait("Place result", result, 0, region)]
    for key in ('"id":"West"', '"mount":"bench"', '"composition_mode":"replace"',
                '"source_faces":'+compact(list(range(n)))):
        a += [wait("Accepted products", "*"+key+"*", role="field")]
    a += [wait("Undo checkpoint", '*"before"*', role="field")]
    a += place_tool(fragment, 44000, args)
    source = "Source workspace package (blank for the bundled bracket scene)"
    second = "Second attributed source in the same frame (optional)"
    dest = "Destination workspace package for placing (blank for an empty fictional world)"
    offset = "Occurrence translation (metres)"
    file = "New output package"
    base = "{home}/ws110-w10-" + str(n) + "x" + args.suffix + "-"
    a += package_path(source, "{home}/East") + package_path(second, "{home}/West")
    a += edit("Selection min, max and new origin (metres)", "[[0.01,-1,-1],[0.03,1,1],[0,0,0]]")
    a += edit(dest, "") + edit(offset, "[0,0,0]") + package_path(file, base+"fragment")
    credit = '*"East", "CC0-1.0"*"West", "CC0-1.0"*'
    preview = 'Expected from selection *2 collision payloads,*credits '+credit+'Crossing triangles retained with their objects {"*'
    a += [button("Preview selection"), wait("Place result", preview, 0, fragment),
          button("Extract fragment"), wait("Place result", preview+" Wrote revision * with 2 placements of *", 0, fragment)]
    a += package_path(source, base+"fragment") + edit(second, "")
    a += [button("Inspect source package"), wait("Place result", "*2 collision payloads,*credits "+credit+"2 placements · *", 0, fragment)]
    a += package_path(file, base+"shared") + [button("Place shared instance"),
          wait("Place result", "*Wrote revision * with 2 placements of *", 0, fragment)]
    a += package_path(dest, base+"shared") + edit(offset, "[5,0,0]")
    a += package_path(file, base+"copies") + [button("Place editable copy"),
          wait("Place result", "*Wrote revision * with 4 placements of *", 0, fragment)]
    a += package_path(dest, base+"copies") + package_path(file, base+"edited")
    a += [button("Edit editable copy"),
          wait("Place result", "Edited the editable copy: * definitions renamed · the shared instance's * definitions equal the fragment's · wrote revision *4 placements · *(edited copy)*", 0, fragment)]
    a += package_path(source, base+"edited")
    a += [button("Inspect source package"), wait("Place result", "*4 collision payloads,*credits "+credit+"4 placements · *(edited copy)*", 0, fragment)]
    return a + ["camera 0 0 zoom 1"]
