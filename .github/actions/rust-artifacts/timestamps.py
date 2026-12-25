import json
import os
from pathlib import Path

source = Path(os.environ["RUNNER_TEMP"]) / "lince-source-snapshot.json"
state = Path(os.environ["CACHE_STATE"])
current = json.loads(source.read_text())
previous = json.loads(state.read_text()) if state.exists() else {}
restored = 0
for name, entry in current.items():
    path = Path(name)
    old = previous.get(name)
    if old and old["identity"] == entry["identity"]:
        os.utime(path, ns=(path.stat().st_atime_ns, old["mtime"]))
        restored += 1
    else:
        os.utime(path, None)
    entry["mtime"] = path.stat().st_mtime_ns
state.parent.mkdir(parents=True, exist_ok=True)
state.write_text(json.dumps(current, sort_keys=True))
print(f"Restored timestamps for {restored}/{len(current)} unchanged build inputs")
with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
    print(f'Build inputs ({os.environ["CACHE_SCOPE"]})', file=summary)
    print(f'- Dependencies: {os.getenv("DEPENDENCY_HIT") or "miss"}', file=summary)
    print(f'- Workspace: {os.getenv("WORKSPACE_HIT") or "miss"}', file=summary)
    print(f'- Matched timestamps: {restored}/{len(current)}', file=summary)
