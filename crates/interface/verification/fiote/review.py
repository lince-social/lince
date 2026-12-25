"""Build drawing-only F4 cases in a scratch directory from the checked-in journeys."""

import json
import sys
from pathlib import Path

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
here = Path(__file__).parent
cases = Path("crates/interface/cases")
tour = (cases / "fiote-tour.case").read_text()
workspace = (cases / "fiote-workspace.case").read_text()


def insert(text, anchor, extra):
    assert text.count(anchor) == 1, anchor
    return text.replace(anchor, anchor + "\n" + extra)


def write(name, text):
    (out / f"{name}.case").write_text(text)


# The same refusal must be repairable with either routing choice. Only a
# named recipient owns the folder and access controls on this thread.
repair = (cases / "fiote-repair.case").read_text()
repair = (repair.replace("case fiote_repair", "case named_repair")
          .replace('data "fiote-repair"', 'data "named-repair"')
          .replace('value "Automatic"', 'value "Lince Fiote"')
          .replace('expect label "Folders" in "Fiote Castle" absent',
                   'expect label "Folders" in "Fiote Castle" shown'))
write("named-repair", insert(repair, 'wait for field "Message" in "Fiote Castle" focused', '''click button "To" in "Fiote Castle"
wait for button "Automatic" in "To" checked
click button "Lince Fiote" in "To"
wait for button "Lince Fiote" in "To" checked
key Escape
wait gone button "Lince Fiote" in "To"
click field "Message" in "Fiote Castle"'''))

# Keep the provider response identical for both ways of requesting just
# the changed words. Also exercise the local model's create/save sequence.
shopping = (cases / "fiote-shopping.case").read_text()
for suffix, verb in (("retry", "Use"), ("send", "Send"), ("saved", "Send")):
    walk = (shopping.replace("case fiote_shopping", f"case shopping_{suffix}")
            .replace('data "fiote-shopping"', f'data "shopping-{suffix}"')
            .replace("Keep my other edit.", f"{verb} only the changed words."))
    if suffix == "saved":
        # Both the save turn and the revision have three steps.
        walk = (walk.replace("when I buy it.", "when I buy it. Save it as Pantry.")
                .replace('wait for label "2 editable notes · 2 toggle buttons"',
                         'wait for label "Saved a Custom Castle"')
                .replace('button "Show 3 steps" in', 'button "Show 3 steps" #2 in'))
    write(f"shopping-{suffix}", walk)


protein = (cases / "fiote-protein.case").read_text()
protein = insert(protein, 'expect button "Any Protein" shown',
                 'expect button "Review rules" painted\nwait rest\nsnapshot "protein-open"')
protein = insert(protein, 'expect button "Thread 1*" in "Fiote Castle" absent',
                 'wait rest\nexpect label "Review rules" in "Fiote Castle" painted\nsnapshot "protein-selected"')
write("protein", protein)

override = tour
for state, name in [("shown", "override"), ("absent", "reverted")]:
    override = insert(override, f'''expect button "Use Fiote's settings again" in "Fiote" {state}\ntree''',
                      f'wait rest\nsnapshot "thread-{name}"')
write("override", override)

setup, end, _ = tour.partition("# 7. A second Fiote")
assert end
setup = setup.replace("case fiote_tour", "case fiote_setup")
for anchor, shot in [
    ('expect any "Answered a test*" in "Fiote" absent', "account"),
    ('expect label "Test reply · *" in "Fiote" absent', "tested"),
    ('expect label "Account status" in "Fiote" absent', "reopened"),
    ('expect any "Unsaved: Model" in "Fiote" shown', "chosen"),
]:
    setup = insert(setup, anchor, f'wait rest\nsnapshot "{shot}"')
write("setup", setup + 'wait rest\nsnapshot "saved-model"\n')

# Use the real clock only in this review. A regular tour stays quick.
opening, sent, _ = workspace.partition('type "Can we work here?"')
assert sent
opening = (opening.replace("case fiote_workspace", "case fiote_stream")
           .replace('data "fiote-workspace"', 'data "fiote-stream"')
           .replace("timeout 30", "timeout 180").replace("patience 10", "patience 0"))
write("stream", opening + '''type "Check a long stream"
key Enter
wait for button "Stop" in "Fiote Castle"
wait for label "Started.*" in "Fiote Castle"
wait for label "Started. Continuing. Finished." in "Fiote Castle"
wait gone button "Stop" in "Fiote Castle"
expect button "Ask Lince Fiote again" in "Fiote Castle" absent
expect label "Started. Continuing. Finished." in "Fiote Castle" shown
wait rest
snapshot "completed"
''')

for name, width, height in [("compact", 520, 510), ("wide", 1200, 722)]:
    write(name, f'''case {name}
tags fiote-look
output 2000x1100
timeout 60
place "Fiote Castle"
wait for button "Thread 1*" in "Fiote Castle"
click button "Thread 1*" in "Fiote Castle"
wait rest
edit on
wait for group "Edit panel"
settle 1
drag group "Fiote Castle" from 878 658 to {width-2} {height-2} over 0.45
settle 1
click button "Done editing"
wait gone group "Edit panel"
wait rest
expect group "Fiote Castle" width {width} within 2
expect group "Fiote Castle" height {height} within 2
tree
snapshot "rest"
click field "Thread title" in "Fiote Castle"
key Ctrl+A
type "Build a project card here with an editable note and a details button"
click field "Message" in "Fiote Castle"
wait for field "Thread title" in "Fiote Castle" value "Build a project card*"
wait rest
expect button "Thread menu" in "Fiote Castle" inside
snapshot "long-title"
click button "Thread menu" in "Fiote Castle"
wait for button "Thread details" in "Thread menu"
settle 0.5
snapshot "menu"
click button "Thread details" in "Thread menu"
wait rest
tree
snapshot "details"
''')

# At 420 px the provider address used to run across the dropdown arrow.
# Exercise the same model and switch checks as the full-size conversation.
chat, marker, _ = (cases / "fiote-chat.case").read_text().partition('snapshot "answer"')
assert marker
chat += marker + "\n"
chat = (chat.replace("case fiote_chat", "case narrow_chat")
        .replace('data "fiote-chat"', 'data "narrow-chat"')
        .replace("output 1600x900", "output 2000x1100"))
narrow = '''wait rest
edit on
wait for group "Edit panel"
settle 1
drag group "Fiote Castle" from 878 658 to 418 518 over 0.45
settle 1
click button "Done editing"
wait gone group "Edit panel"
wait rest
expect group "Fiote Castle" width 420 within 2
expect group "Fiote Castle" height 520 within 2'''
# The default preset stacks the name and availability with 2 px above
# and below. Press and release one pixel above the last row's lower edge.
recipient_height = (14 + 13) * 1.2 + 2 * 2
write("narrow-recipient", f'''case narrow_recipient
tags fiote
output 2000x1100
timeout 90
patience 12
provider scripted
place "Fiote Castle"
wait for button "Thread 1*" in "Fiote Castle"
{narrow}
click field "Message" in "Fiote Castle"
wait for field "Message" in "Fiote Castle" focused
type "Keep this draft"
click button "To" in "Fiote Castle"
wait for button "Automatic" in "To" focused
click button "To" in "Fiote Castle"
wait gone button "Automatic" in "To"
click button "To" in "Fiote Castle"
wait for button "Automatic" in "To" focused
key Tab
key Tab
wait for button "Lince Fiote" in "To" focused
expect button "Lince Fiote" in "To" inside
expect button "Lince Fiote" in "To" painted
expect button "Lince Fiote" in "To" height {recipient_height} within 0.5
snapshot "last"
drag button "Lince Fiote" in "To" from 80 {recipient_height - 1} to 80 {recipient_height - 1}
wait for button "Lince Fiote" in "To" checked
key Escape
wait gone button "Automatic" in "To"
expect button "To" in "Fiote Castle" focused
key Tab
expect button "Add to message" in "Fiote Castle" focused
key Tab
expect field "Message" in "Fiote Castle" focused
expect field "Message" in "Fiote Castle" value "Keep this draft"
expect button "To" in "Fiote Castle" value "Lince Fiote"
wait rest
snapshot "returned"
''')
chat = insert(chat, 'wait for button "Thread 1*" in "Fiote Castle"', narrow)
write("narrow-chat", chat + '''click button "Thread menu" in "Fiote Castle"
click button "Thread details" in "Thread menu"
wait for check "Chat only for Lince Fiote" in "Fiote Castle" checked
expect check "Chat only for Lince Fiote" in "Fiote Castle" inside
expect combo "Model for Lince Fiote" in "Fiote Castle" height 34 within 0.5
wait rest
tree
snapshot "details"
''')

# The same two models on two accounts exposed overlapping addresses in
# the old fixed-height list. Exercise search, selection and reset at 420.
accounts, marker, _ = (cases / "fiote-accounts.case").read_text().partition('snapshot "thread-restored"')
assert marker
accounts = (accounts.replace("case fiote_accounts", "case narrow_models")
            .replace("output 1600x900", "output 2000x1100"))
accounts = insert(accounts, 'wait for field "Thread title" in "Fiote Castle" value "Which endpoint first?"', narrow)
accounts = insert(accounts, 'snapshot "thread-blue"', '''expect combo "Model for Design" in "Fiote Castle" inside
expect combo "Model for Design" in "Fiote Castle" height 34 within 0.5
expect combo "Model for Design" in "Fiote Castle" value "Scripted Careful · 127.0.0.1:*/v1/blue"
tree''')
accounts = insert(accounts, 'wait for row "Scripted Brisk*/v1/green" in "Model for Design choices"',
                  '''expect row "Scripted Brisk*/v1/green" in "Model for Design choices" inside
expect row "Scripted Careful*/v1/green" in "Model for Design choices" inside
expect row "Scripted Careful · Custom endpoint · */v1/green" in "Model for Design choices" inside
tree''')
write("narrow-models", accounts + 'snapshot "thread-restored"\n')

# The live access text gets longer while sharing. Both actions must still fit
# under a narrow title and disappear when the person takes access back.
start, marker, _ = (cases / "fiote-ollama.case").read_text().partition('snapshot "locate"')
assert marker
start = (start.replace("case fiote_ollama", "case narrow_sketch")
         .replace('data "fiote-ollama"', 'data "narrow-sketch"')
         .replace("output 1152x768", "output 2000x1100"))
write("narrow-sketch", start + '''edit on
wait for group "Edit panel"
settle 1
drag group "Fiote Castle" from 878 658 to 418 518 over 0.45
settle 1
click button "Done editing"
wait gone group "Edit panel"
wait rest
expect group "Fiote Castle" width 420 within 2
expect group "Fiote Castle" height 520 within 2
expect button "Workspace access" in "Fiote Castle" inside
expect button "Show on canvas" in "Fiote Castle" inside
snapshot "compact"
click button "Show on canvas" in "Fiote Castle"
wait for field "Editable text in Sand" inside
wait for button "Toggle details" inside
expect field "Message" in "Fiote Castle" inside
click button "Workspace access" in "Fiote Castle"
wait for button "Share sketch view"
click button "Share sketch view"
wait for button "Stop sharing view"
key Escape
wait gone button "Stop sharing view"
wait rest
expect button "Workspace access" in "Fiote Castle" value "Workspace access · Lince Fiote can edit sketches and see the shared view"
expect button "Workspace access" in "Fiote Castle" inside
expect button "Show on canvas" in "Fiote Castle" painted
expect button "Show on canvas" in "Fiote Castle" inside
snapshot "shared"
click button "Workspace access" in "Fiote Castle"
wait for button "Revoke access"
click button "Revoke access"
wait gone button "Workspace access" in "Fiote Castle"
expect button "Show on canvas" in "Fiote Castle" absent
expect field "Message" in "Fiote Castle" focused
wait rest
snapshot "revoked"
''')

# When both speakers have access, show each sketch by the right name. After
# revoking just one, the remaining sketch is a single click from the thread.
start, marker, _ = workspace.partition('key Escape\nwait gone button "Automatic" in "To"\nwait for combo "In"')
assert marker
start = (start.replace("case fiote_workspace", "case two_sketches")
         .replace('data "fiote-workspace"', 'data "two-sketches"'))
write("two-sketches", start + '''click button "Lince Fiote" in "To"
wait for button "Lince Fiote" in "To" checked
expect button "Design" in "To" checked
key Escape
wait gone button "Automatic" in "To"
click field "Message" in "Fiote Castle"
type "Build a project card for each team."
key Enter
wait for button "Allow here" in "Fiote Castle"
wait for label "1 of 2" in "Fiote Castle"
expect button "Show on canvas" in "Fiote Castle" absent
click button "Allow here" in "Fiote Castle"
wait gone label "1 of 2" in "Fiote Castle"
wait for label "Your project card is ready*" in "Fiote Castle"
wait for button "Show on canvas" in "Fiote Castle" inside
wait for button "Allow here" in "Fiote Castle"
click button "Allow here" in "Fiote Castle"
wait gone button "Stop" in "Fiote Castle"
wait gone button "Allow here" in "Fiote Castle"
wait for field "Editable text in Sand" count 2
expect button "Show on canvas" in "Fiote Castle" absent
expect button "Workspace access" in "Fiote Castle" value "Workspace access · 2 Fiotes can edit sketches"
click button "Workspace access" in "Fiote Castle"
wait for button "Revoke access" count 2
wait for button "Show on canvas" count 2
wait rest
snapshot "both"
expect button "Show on canvas" #1 inside
expect button "Show on canvas" #2 inside
click button "Show on canvas" #1
wait gone button "Revoke access"
click button "Workspace access" in "Fiote Castle"
wait for button "Show on canvas" count 2
click button "Show on canvas" #2
wait gone button "Revoke access"
click button "Workspace access" in "Fiote Castle"
wait for button "Revoke access" count 2
click button "Share sketch view" #1
wait for button "Stop sharing view" count 1
expect button "Share sketch view" count 1
click button "Revoke access" #1
wait for button "Revoke access" count 1
expect button "Stop sharing view" absent
key Escape
wait gone button "Revoke access"
wait for button "Show on canvas" in "Fiote Castle" inside
wait rest
snapshot "single"
click button "Workspace access" in "Fiote Castle"
wait for button "Revoke access"
click button "Revoke access"
wait gone button "Workspace access" in "Fiote Castle"
expect button "Show on canvas" in "Fiote Castle" absent
expect field "Editable text in Sand" count 2
''')

# Logical pixels from the mounted controls in Fiote.md. Check the preset
# after switching it on an open thread, including the actual Voice hit boxes.
# A button uses body type, 5 units of vertical padding on each side
# and the preset's control border. Its 30 px minimum includes both edges.
def button_height(theme):
    filename = {"moss": "moss.json", "pink": "comfy-pink.json"}.get(theme)
    tokens = {}
    if filename:
        preset = Path("crates/presentation-models/themes") / filename
        tokens = json.loads(preset.read_text())["tokens"]
    line = 14 * 1.2 * tokens.get("FontSize", 16) / 16
    padding = 5 * tokens.get("Padding", 8) / 8
    return max(30, line + 2 * (padding + tokens.get("ControlBorder", 1)))


#                value, six-line field, caption gap, editor top gap
sizes = {
    "dark": (34, 124, 113, 13),
    "light": (34, 124, 113, 13),
    "moss": (38, 125, 116, 15.5),
    "pink": (42, 134, 123, 17),
}
for theme, (value, six_lines, gap, top) in sizes.items():
    button = button_height(theme)
    look = (here / f"look-{theme}.case").read_text()
    start = look[:look.index("snapshot")]
    # A Square can respond to a press even when its label is entirely
    # clipped. Check the text areas and the pixels, on both copies.
    card = workspace.replace("case fiote_workspace", f"case project_{theme}")
    card = card.replace('data "fiote-workspace"', f'data "project-{theme}"')
    if theme != "dark":
        card = insert(card, 'wait for button "Thread 1*" in "Fiote Castle"',
                      start[start.index("edit on"):])
    for shot, count in [("card", 3), ("copy", 6)]:
        checks = [f'expect label "Text in Sand" #{i} {state}'
                  for i in range(1, count + 1) for state in ("inside", "painted")]
        card = insert(card, f'snapshot "{shot}"', "\n".join(checks))
    write(f"project-{theme}", card)

    settings = start.replace("fiote_look_", "instructions_") + f'''expect field "Search" in "Fiote Castle" height {value} within 0.5
expect combo "In" in "Fiote Castle" height {value} within 0.5
expect button "To" in "Fiote Castle" height {value} within 0.5
expect field "Message" in "Fiote Castle" height {value} within 0.5
click button "Settings" in "Fiote Castle"
wait for button "Fiotes" in "Fiote Castle"
click button "Fiotes" in "Fiote Castle"
wait for button "Lince Fiote" in "Fiote Castle"
click button "Lince Fiote" in "Fiote Castle"
wait for field "Instructions" in "Fiote Castle"
wait rest
expect field "Name" in "Fiote Castle" height {value} within 0.5
expect combo "Inherits from" in "Fiote Castle" height {value} within 0.5
expect combo "Model" in "Fiote Castle" height {value} within 0.5
click field "Instructions" in "Fiote Castle"
'''
    lines = [f"Line {i}" for i in range(1, 8)]
    for label, text in [("narrow", "iiii " * 75), ("wide", "WWWW " * 75),
                        ("six", r"\n".join(lines[:6])), ("seven", r"\n".join(lines))]:
        hint = "painted" if label in ("wide", "seven") else "showing 0"
        settings += f'''key Ctrl+A
type "{text}"
wait for field "Instructions" in "Fiote Castle" value "{text}"
sleep 0.3
wait rest
expect label "Scroll inside Instructions to read more" in "Fiote Castle" {hint}
tree
snapshot "{theme}-{label}"
'''
        # The editor grows by a line, while the next caption stays at the
        # edge of the same six-line viewport. A clipped editor fails here.
        if label == "six":
            settings += f'''expect field "Instructions" in "Fiote Castle" height {six_lines}
expect label "Instructions" in "Fiote Castle" above label "Saves as you type" in "Fiote Castle" gap {gap} within 1
'''
        if label == "seven":
            # The caret must move the editor by one line relative to Name.
            # A negative offset is the portion above the clipped viewport.
            advance = 21 if theme == "pink" else 20
            settings += f'''expect field "Instructions" in "Fiote Castle" height {six_lines + 20} within 1.5
expect label "Instructions" in "Fiote Castle" above label "Scroll inside Instructions to read more" in "Fiote Castle" gap {gap} within 1
key Ctrl+Home
wait rest
expect field "Name" in "Fiote Castle" above field "Instructions" in "Fiote Castle" gap {top} within 1
snapshot "{theme}-first"
key Ctrl+End
wait rest
expect field "Name" in "Fiote Castle" above field "Instructions" in "Fiote Castle" gap {top - advance} within 1
snapshot "{theme}-last"
'''
    settings += f'''click button "Voice" in "Fiote Castle"
wait for button "Check microphone (3 seconds)" in "Fiote Castle"
wait rest
expect combo "Microphone" in "Fiote Castle" height {value} within 0.5
expect button "Check microphone (3 seconds)" in "Fiote Castle" height {button} within 0.5
expect button "Download Speech model" in "Fiote Castle" height {button} within 0.5
tree
snapshot "{theme}-voice"
'''
    write(f"instructions-{theme}", settings)

    # Keep setup and the first Design turn, then stop, failure and retry.
    active = (tour[:tour.index("# 7.")] + tour[tour.index("# 8."):tour.index("# 9.")]
              + tour[tour.index("# 14."):tour.index("# 16.")])
    active = active.replace("case fiote_tour", "case active_" + theme)
    if theme != "dark":
        preset = start[start.index("edit on"):].replace('click button "Done editing"',
            'click button "Workspace, canvas and interface"\nclick button "Done editing"')
        active = active.replace('place "Record Castle"', preset + 'place "Record Castle"')
    active = insert(active, 'expect button "Stop" in "Fiote" shown', '''sleep 1
snapshot "work"
sample 2
snapshot "work2"''')
    active = insert(active, 'expect label "One more thing." in "Fiote" shown', 'sleep 0.3\nsnapshot "waiting"')
    active = insert(active, 'wait for label "Needs you" in "Fiote"', 'wait rest\nsnapshot "failed"')
    # The last text delta can arrive before the provider finishes the turn.
    active += '''wait gone button "Stop" in "Fiote"
wait rest
idle 2
click field "Message" in "Fiote"
type "Take it slow in the background"
key Enter
wait for label "Who is writing" in "Fiote" value "Design is working…"
click button "Thread 1*" in "Fiote"
wait for field "Thread title" in "Fiote" value "Thread 1"
wait for button "Where does adding a contact* · Design is working · *" in "Fiote"
sleep 1
snapshot "sidebar"
sample 2
snapshot "sidebar2"
camera 10000 10000
settle 1
idle 1
camera 0 0
settle 1
click button "Where does adding a contact*" in "Fiote"
wait for field "Thread title" in "Fiote" value "Where does adding a contact*"
wait gone button "Stop" in "Fiote"
edit on
click button "Customization"
wait for button "Workspace, canvas and interface"
expect button "Shader reduced motion: Off" absent
click button "Workspace, canvas and interface"
click button "Interface controls and effects"
wait for button "Interface controls and effects" expanded
expect button "Shader reduced motion: Off" count 1
click button "Shader reduced motion: Off"
wait for button "Shader reduced motion: On"
click button "Done editing"
wait gone group "Edit panel"
wait rest
click field "Message" in "Fiote"
type "Take it slow and keep still"
key Enter
wait for label "Who is writing" in "Fiote" value "Design is working…"
wait for button "Where does adding a contact* · Design is working · *" in "Fiote"
sleep 1
snapshot "still"
sample 2
snapshot "still2"
click button "Stop" in "Fiote"
wait gone button "Stop" in "Fiote"
wait rest
idle 2
'''
    write(f"active-{theme}", active)
