# Writes one speed case per store kind (every Sand and Castle) into crates/interface/cases/speed:
# `python3 .github/speed/gen.py [slug or name ...]`. Each case: 5 s of the empty workspace at rest;
# the component placed, 2 s, settled; 5 s at rest; a 60-step camera pan, settled; 5 s at rest.
import os, re, sys
names = """Square|Plain text|Editable text|Operation|Overview|Time Castle|Access Control|Visibility|Trust|Video Castle|Terminal|Configuration|Organ|Todo|Ontology|Image Sand|Link Sand|Freedoom|Local media test|Drawing Sand|Extension Editor|Dropdown Sand|Sync Castle|Organ Castle|Hand Camera|Instinct|Protein Castle|Karma Castle|Frequency Castle|Transfer Castle|Command Castle|Fiote Castle|Record Castle|Relation Castle|Recorder Castle|Document Viewer Castle|Demeter Castle|File Explorer Castle|IDE Castle|Shader Castle|Assertion Castle|Calendar|Map|Simulation Castle|Kanban|Composition|Custom Castles|Topology|Physical Workspace|Location|Laboratory""".split("|")
only = sys.argv[1:]
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "crates", "interface", "cases", "speed")
os.makedirs(out, exist_ok=True)
for n in names:
    slug = re.sub(r"[^a-z0-9]+", "-", n.lower()).strip("-")
    if only and slug not in only and n not in only:
        continue
    lines = [f"case speed-{slug}", "tags speed", "output 1920x1080", "timeout 20", "continue", "",
             "camera 0 0", "settle 10", "# empty workspace at rest", "sleep 5",
             f'place "{n}"', "sleep 2", "settle 15", "# at rest after opening", "sleep 5", "# pan"]
    for i in range(1, 61):
        lines += [f"camera {i*10} 0", "sleep 0.016"]
    lines += ["settle 10", "# at rest after panning", "sleep 5"]
    open(os.path.join(out, f"speed-{slug}.case"), "w").write("\n".join(lines) + "\n")
print(len(os.listdir(out)), "cases")
