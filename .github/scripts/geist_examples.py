"""Give Cargo the reference examples as one test in the CI checkout.

Laboratory owns all five dependencies. Cargo resolves the same crate features,
transitive libraries, compiler wrappers and native search paths as the product.
"""
import os
from pathlib import Path
import re

if os.environ.get("GITHUB_ACTIONS") != "true":
    raise SystemExit("Generate plan tests only in the disposable Actions checkout")
sources = sorted(Path("institute/trails/geist").glob("[0-9][0-9]-*.lingua"))
if [p.name[:2] for p in sources] != [f"{n:02}" for n in range(1, 17)]:
    raise SystemExit("Incomplete Geist plan")
modules = []
for path in sources:
    code = "\n".join(re.findall(r"^`{3}rust\n(.*?)^`{3}$", path.read_text(), re.M | re.S))
    if "#[test]" not in code:
        raise SystemExit(f"Missing reference test in {path}")
    modules.append("mod g" + path.name[:2] + " {\n" + code + "\n}")
with Path("crates/laboratory/tests/geist_plan.rs").open("x") as test:
    test.write("\n".join(modules))
