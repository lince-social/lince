import argparse
import json
import math
import re
import statistics
import struct
import subprocess
import sys
from pathlib import Path


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def p95(values):
    return sorted(values)[math.ceil(len(values) * 0.95) - 1]


def crossing(values, t):
    for i, (a, b) in enumerate(zip(values, values[1:])):
        if a > t >= b:
            return i + (a - t) / (a - b)
    raise ValueError("Missing edge crossing")


def measure_edge(sample):
    positions, widths = [], []
    for y in range(212, 346):
        start = round(250 + (y - 220) / 13) - 8
        strip = [sample(x, y) for x in range(start, start + 16)]
        sky = statistics.median(strip[:3])
        jamb = statistics.median(strip[-3:])
        require(sky - jamb > 90, f"Missing sky or frame at row {y}")
        profile = [(g - jamb) / (sky - jamb) for g in strip]
        require(all(b - a < 0.12 for a, b in zip(profile, profile[1:])),
                f"Obstructed edge at row {y}")
        positions.append(start + sum(max(0.0, min(1.0, t)) for t in profile))
        widths.append(crossing(profile, 0.1) - crossing(profile, 0.9))
    fit = statistics.linear_regression(range(len(positions)), positions)
    require(0.065 <= fit.slope <= 0.089 and abs(fit.intercept - 249.4) <= 3,
            "Camera or portal pose does not match the 1600x1000 reference")
    errors = [abs(x - (fit.slope * i + fit.intercept)) for i, x in enumerate(positions)]
    rms = math.sqrt(statistics.mean(e * e for e in errors))
    failures = []
    if rms > 0.20 or p95(errors) > 0.35:
        failures.append("stair steps")
    if p95(widths) > 1.65:
        failures.append("edge spread")
    return dict(rows=len(positions), slope=round(fit.slope, 5),
                rms_px=round(rms, 4), p95_error_px=round(p95(errors), 4),
                p95_width_px=round(p95(widths), 4), failures=failures)


def image_data(path, width, height):
    data = path.read_bytes()
    require(data[:8] == b"\x89PNG\r\n\x1a\n" and len(data) >= 24
            and struct.unpack(">II", data[16:24]) == (width, height),
            f"Expected an original {width}x{height} PNG")
    pixels = subprocess.run(
        ["ffmpeg", "-v", "error", "-threads", "1", "-f", "png_pipe", "-i", "pipe:0",
         "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"],
        input=data, check=True, stdout=subprocess.PIPE).stdout
    require(len(pixels) == width * height * 3, "Incomplete capture")
    return pixels


def map_reference(reference, candidate):
    for image, size in [(reference, (3200, 2000)), (candidate, (1600, 1000))]:
        with image.open("rb") as f:
            header = f.read(24)
        require(header.startswith(b"\x89PNG\r\n\x1a\n") and len(header) == 24
                and struct.unpack(">II", header[16:]) == size, "Expected a matching 2× and 1× capture")
    args = ["ffmpeg", "-threads", "1", "-hide_banner", "-nostats", "-loglevel", "info",
            "-i", str(reference), "-i", str(candidate), "-filter_complex_threads", "1",
            "-filter_complex", "[0:v]format=gray,scale=1600:1000:flags=area,crop=1440:780:80:60,split[a][b];"
            "[1:v]format=gray,crop=1440:780:80:60,split[c][d];[c][a]ssim[s];[d][b]psnr[p]",
            "-map", "[s]", "-map", "[p]", "-f", "null", "-"]
    log = subprocess.run(args, check=True, capture_output=True, text=True).stderr
    score = re.search(r"SSIM Y:([0-9.]+)", log)
    ratio = re.search(r"PSNR y:([0-9.]+|inf)", log)
    require(score and ratio, "No SSIM or PSNR reading")
    ssim, psnr = float(score[1]), float(ratio[1])
    target = image_data(candidate, 1600, 1000)[1::3]
    core = b"".join(target[1600 * y + 80:1600 * y + 1520] for y in range(60, 840, 5))
    require(max(core) - min(core) > 90 and statistics.pstdev(core) > 8, "Blank city capture")
    return dict(reference=reference.name, ssim=ssim, psnr_db=psnr if math.isfinite(psnr) else None,
                failures=[] if ssim >= 0.95 and psnr >= 30 else ["map framing or image fidelity"])


def clock_grid(path):
    green = image_data(path, 1920, 1200)[1::3]
    pitch = 1200 / (1.24 * 15) * 1.08
    counts = []
    for row in range(15):
        hits = 0
        for column in range(20):
            x = round(960 + (column - 9.5) * pitch)
            y = round(600 + (row - 7) * pitch)
            bars = [green[(y + dy) * 1920 + x - 22:(y + dy) * 1920 + x + 22]
                    for dy in range(-13, 14)]
            digits = b"".join(bars[6:-6])
            dark = b"".join(bars[:4] + bars[-4:])
            hits += (80 <= sum(i > 119 for i in digits) <= 325
                     and sum(i < 45 for i in digits) >= 231
                     and sum(i < 45 for i in dark) >= 240)
        counts.append(hits)
    failures = [] if sum(counts) == 300 else ["occluded or unreadable clocks"]
    return dict(clock_patterns=sum(counts), rows=counts, failures=failures)


def image_check(path):
    pixels = image_data(path, 1600, 1000)
    def green(x, y):
        return pixels[3 * (1600 * y + x) + 1]

    report = measure_edge(green)
    inside = []
    for y in range(221, 344):
        centre = round(259 + (y - 220) / 13)
        strip = [green(x, y) for x in range(centre - 4, centre + 6)]
        low, high = min(strip), max(strip)
        if high - low < 90 or strip[-1] - strip[0] < 90:
            break
        inside.append(centre + 6 - sum((v - low) / (high - low) for v in strip))
    if len(inside) == 123:
        fit = statistics.linear_regression(range(len(inside)), inside)
        if 0.065 < fit.slope < 0.089:
            report["inner_rms_px"] = round(statistics.pstdev(
                x - fit.slope * i for i, x in enumerate(inside)), 4)
    return report


def motion_quality(samples):
    if not any("world_draws" in s for s in samples):
        return None
    columns = ["single_sample", "multisampled"]
    tiers = ["native", "native_lighter_shadows", "85%", "70%", "50%"]
    summary = {}
    for view in ("primary", "portals"):
        counts = [[0, 0] for _ in tiers]
        for sample in samples:
            data = sample.get("world_draws", {})
            rows = data.get(view + "_by_tier")
            require(data.get("columns") == columns and isinstance(rows, list) and len(rows) == len(tiers),
                    "Missing or incompatible world sampling data")
            for totals, row in zip(counts, rows):
                require(isinstance(row, list) and len(row) == 2 and all(type(n) is int and n >= 0 for n in row),
                        "Invalid world sampling counts")
                for index, n in enumerate(row):
                    totals[index] += n
        summary[view] = dict(draws=sum(map(sum, counts)), native=sum(map(sum, counts[:2])),
                             multisampled=sum(row[1] for row in counts), by_tier=dict(zip(tiers, counts)))
    return dict(columns=columns, **summary)


def desktop_check(data, scored=False):
    suite = data.get("cases", [data])
    cases = {case["case"]: case for case in suite}
    grid = cases.get("earth_grid", suite[0] if len(suite) == 1 else None)
    require(grid is not None and grid["passed"], "No passing Earth load replay")
    require(all(case["passed"] for case in suite), "Desktop replay includes failed cases")
    if len(suite) > 1:
        require({"graphics", "graphics_reopen", "earth_grid", "earth_portal"}.issubset(cases),
                "Incomplete desktop suite")
    steps = grid["steps"]
    def step(prefix):
        entries = [s["detail"] for s in steps if s["step"].startswith(prefix) and "detail" in s]
        require(len(entries) == 1, f"Expected exactly one {prefix} check")
        return entries[0]
    clocks = step("stress grid")
    models = step("stress instances")
    require(clocks["columns"] * clocks["rows"] == clocks["live"] == 300, "Incomplete live clock grid")
    require(models["instances"] == 3000 and 0 < models["visible"] <= 3000,
            "Missing populated 3D viewport")
    pictures = {s["step"] for s in steps if s.get("detail", {}).get("picture")}
    require(all(f'snapshot "{key}"' in pictures for key in ["before", "grid", "populated", "pan"]),
            "Incomplete scene captures")
    samples = []
    release_ms = []
    down = set()
    for s in steps:
        key = s["step"].split()
        if key[0] == "press":
            down.add(key[1])
        elif key[0] == "release":
            if key[1] in {"W", "A", "S", "D"}:
                require(key[1] in down, "Movement release without a press")
                release_ms.append(s["ms"])
            down.discard(key[1])
        elif key[0] == "sample" and down.intersection("WASD"):
            samples.append(s["detail"])
    require(not down, "Missing release in camera replay")
    require(release_ms and all(math.isfinite(ms) and ms >= 0 for ms in release_ms),
            "Missing release timing")
    require(samples and all(s["shown"] > 0 and math.isfinite(s["seconds"]) and s["seconds"] > 0 for s in samples),
            "No frames presented during motion")
    seconds = sum(s["seconds"] for s in samples)
    shown = sum(s["shown"] for s in samples)
    late = sum(s["stage_presentations"]["late"] for s in samples)
    unknown = sum(s["stage_presentations"]["unknown"] for s in samples)
    skipped = sum(s["skipped"] for s in samples)
    quality = motion_quality(samples)
    failures = []
    if scored:
        require(seconds >= 10 and all("process" in s for s in samples),
                "Use a measured binary and at least ten seconds of active motion")
        if late > shown / 100 or shown / seconds < 59:
            failures.append("frame deadlines")
        if unknown or skipped:
            failures.append("unknown or skipped presentations")
        if max(release_ms) > 100:
            failures.append("delayed key release")
        if quality is not None:
            if not quality["primary"]["draws"]:
                failures.append("no world draws during motion")
            if 'snapshot "earth-to-earth"' in pictures and not quality["portals"]["draws"]:
                failures.append("no portal draws during motion")
    return dict(scenario="application replay", cases=len(cases), live_clocks=clocks["live"],
                submitted_instances=models["instances"], visible_instances=models["visible"],
                moving_seconds=round(seconds, 3), shown=shown, late=late, unknown=unknown,
                skipped=skipped, scored=scored, fps=round(shown / seconds, 2), world_draws=quality,
                release_p95_ms=round(p95(release_ms), 3),
                release_max_ms=round(max(release_ms), 3), failures=failures)


def self_test():
    sample = {"shown": 600, "seconds": 10, "process": {}, "skipped": 0,
              "stage_presentations": {"late": 0, "unknown": 0}}
    grid = {"case": "earth_grid", "passed": True, "steps": [
        {"step": "stress grid", "detail": {"live": 300, "columns": 20, "rows": 15}},
        {"step": "stress instances", "detail": {"instances": 3000, "visible": 2904}},
        *[{"step": f'snapshot "{name}"', "detail": {"picture": name}}
          for name in ("before", "grid", "populated", "pan")],
        {"step": "sample 5", "detail": {"shown": 0, "seconds": 5}},
        {"step": "press D"}, {"step": "sample 10", "detail": sample}, {"step": "release D", "ms": 2}]}
    require(desktop_check(grid, True)["fps"] == 60, "Idle samples influenced motion")
    sample["world_draws"] = dict(columns=["single_sample", "multisampled"],
                                primary_by_tier=[[0, 100], [0, 50], [0, 50], [400, 0], [0, 0]],
                                portals_by_tier=[[0, 0]] * 5)
    quality = motion_quality([sample, sample])
    primary = quality["primary"]
    require(primary["draws"] == 1200 and primary["native"] == 300 and primary["multisampled"] == 400
            and quality["portals"]["draws"] == 0, "Incorrect world sampling counts")
    grid["steps"].append({"step": 'snapshot "earth-to-earth"', "detail": {"picture": True}})
    require(desktop_check(grid, True)["failures"] == ["no portal draws during motion"],
            "An inactive portal passed")
    grid["steps"].pop()
    grid["steps"][-1]["ms"] = 40000
    require(desktop_check(grid, True)["failures"] == ["delayed key release"], "Held key went undetected")
    grid["steps"][-1]["ms"] = 2
    sample["stage_presentations"]["late"] = 7
    require(desktop_check(grid, True)["failures"] == ["frame deadlines"], "Late application frames were missed")
    grid["steps"][0]["detail"]["live"] = 299
    try:
        desktop_check(grid)
    except ValueError:
        pass
    else:
        raise ValueError("An incomplete clock grid passed")
    def pixel(x, y, rounding, spread):
        edge = 250 + (y - 220) / 13
        if rounding:
            edge = round(edge / rounding) * rounding
        return 18 + 192 * max(0, min(1, 0.5 + (edge - x - 0.5) / spread))

    for rounding, spread, fails in [(0, 1, []), (0.25, 1, []), (1, 1, ["stair steps"]),
                                    (2, 1, ["stair steps"]), (0, 4, ["edge spread"])]:
        outcome = measure_edge(lambda x, y: pixel(x, y, rounding, spread))
        require(outcome["failures"] == fails, str(outcome))
    try:
        measure_edge(lambda x, y: 48)
    except ValueError:
        return
    raise ValueError("A blank frame passed")


def movement(before, after):
    first = image_data(before, 1920, 1200)[1::12]
    second = image_data(after, 1920, 1200)[1::12]
    changed = sum(abs(a - b) > 25 for a, b in zip(first, second)) / len(first)
    return dict(changed_fraction=round(changed, 4),
                failures=[] if changed > 0.01 else ["stationary camera"])


def check_captures(directory):
    report = json.loads((directory / "results.json").read_text())
    cases = {case["case"]: case for case in report["cases"]}
    frames = directory / "frames"
    yield "door", image_check(frames / "earth_portal" / "earth-to-earth.png")
    for scene in ("earth_grid", "earth_portal_grid"):
        folder = frames / scene
        for name in ("grid", "populated"):
            yield f"{scene}/{name}", clock_grid(folder / f"{name}.png")
        yield f"{scene}/pan", movement(folder / "populated.png", folder / "pan.png")
        yield f"{scene}/replay", desktop_check(cases[scene])
    for name in ("stable.png", "plan.png", "return.png"):
        yield f"map/{name}", map_reference(frames / "earth_hidpi" / name, frames / "earth_native" / name)


def main():
    parser = argparse.ArgumentParser(description="Check paired Earth captures or score a measured camera replay")
    parser.add_argument("path", type=Path, help="The capture directory, or the measured JSON report with --score-desktop")
    parser.add_argument("--score-desktop", action="store_true")
    args = parser.parse_args()
    self_test()
    if args.score_desktop:
        result = desktop_check(json.loads(args.path.read_text()), True)
        print(json.dumps(result, allow_nan=False))
        return int(bool(result["failures"]))
    failed = False
    for check, result in check_captures(args.path):
        print(json.dumps(dict(check=check, **result), allow_nan=False))
        failed |= bool(result["failures"])
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
