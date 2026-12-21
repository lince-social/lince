"""Exercise the independent paired authoring checker without a performance run."""
import runpy
import unittest
from pathlib import Path

check = runpy.run_path(str(Path(__file__).with_name("ailuros-authoring-report.py")))
totals = check["totals"]
qualify = check["qualify"]


def comparison(measured):
    case = dict(measurement_complete=True, noise_only=False, repeat=[], review=[], state="compared")
    for key in ("cpu_ms", "elapsed_ms", "throughput", "peak_resident_kib", "rust_peak_bytes"):
        case[key + "_median_ratio"] = None if key == "rust_peak_bytes" and not measured else 1
    result = {"comparison": case}
    for side in ("candidate", "baseline"):
        peak = 120 if measured else None
        unit = "measured phases per wall s"
        rows = []
        for _ in range(5):
            phases = [dict(elapsed_ms=10, cpu_ms=3, baseline=False, peak_kib=42,
                           rust_peak_bytes=peak, rust_live_bytes=80 if measured else None)
                      for _ in range(2)]
            rows.append(dict(cpu_ms=6, elapsed_ms=20, latency_p95_ms=10, phases=phases,
                             throughput=dict(value=100, unit=unit), peak_resident_kib=42,
                             rust_peak_bytes=peak))

        def group(value):
            return dict(samples=[value] * 5 if value else [], median=value, worst=value)

        result[side] = dict(runs=rows, failures=[], cpu_ms=group(6), elapsed_ms=group(20),
                            throughput=dict(group(100), unit=unit), peak_resident_kib=group(42),
                            latency_p95_ms=dict(per_run=[10] * 5, median=10, worst=10),
                            rust_peak_bytes=group(peak))
    return result


class Checks(unittest.TestCase):
    def test_every_run_and_peak_is_required_in_its_mode(self):
        for measured in (True, False):
            self.assertEqual(totals(comparison(measured), 0, measured), [])
            for broken in (
                lambda g: g["runs"].pop(),
                lambda g: g["failures"].append(2),
                lambda g: g["peak_resident_kib"].update(worst=40),
                lambda g: g["latency_p95_ms"]["per_run"].pop(),
                lambda g: g["elapsed_ms"].update(median=19),
                lambda g: g["runs"][2]["phases"][1].update(peak_kib=100),
                lambda g: g["runs"][1].update(rust_peak_bytes=0),
                lambda g: g["throughput"].update(unit="frames/s"),
            ):
                data = comparison(measured)
                broken(data["baseline"])
                with self.assertRaises(ValueError):
                    totals(data, 1, measured)

    def test_spread_and_review_must_agree_with_the_raw_samples(self):
        data = comparison(True)
        data["candidate"]["runs"][1].update(cpu_ms=7)
        data["candidate"]["cpu_ms"].update(samples=[6, 7, 6, 6, 6], worst=7)
        with self.assertRaises(ValueError):
            totals(data, 1, True)
        data["comparison"].update(state="repeat", noise_only=True,
                                  repeat=["candidate: cpu_ms noisy (spread past 10% of its median)"])
        self.assertEqual(totals(data, 1, True), [])
        data = comparison(True)
        for row in data["candidate"]["runs"]:
            row.update(cpu_ms=7)
        data["candidate"]["cpu_ms"].update(samples=[7]*5, median=7, worst=7)
        data["comparison"].update(cpu_ms_median_ratio=7/6)
        with self.assertRaises(ValueError):
            totals(data, 1, True)
        alert = ["cpu_ms rose by more than 10%"]
        data["comparison"].update(state="review", review=alert)
        self.assertEqual(totals(data, 1, True), alert)

    def test_reconciliation_does_not_approve_recurring_flags_or_a_failed_attempt(self):
        report = dict(cases=[dict(passed=True)], passed=1, failed=0)
        result = dict(temperature="warm", comparison="compared", review=[], repeated_alerts=[], outstanding=[])
        qualify(report, result)
        for change in (dict(comparison="repeat"), dict(review=["operation"]),
                       dict(repeated_alerts=["cpu_ms"]), dict(outstanding=["new operation"])):
            with self.assertRaises(ValueError):
                qualify(report, dict(result, **change))
        with self.assertRaises(ValueError):
            qualify(dict(report, failed=1), result)


if __name__ == "__main__":
    unittest.main()
