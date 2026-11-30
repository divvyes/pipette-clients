"""Render a pipette-cactus result JSON as a Markdown table.

usage: python3 summarize.py result.json
"""

import json
import statistics
import sys


def main() -> None:
    doc = json.load(open(sys.argv[1]))
    dev = doc["device"]
    print(f"Ran on: {dev['model']} (Android {dev['android_release']}, {dev['abi']}, "
          f"CPUs {dev['cpus_online']}, emulator={dev['emulator']}); "
          f"{doc['runtime']} {doc['runtime_version']}, model {doc['model']}, {doc['client']}.")
    print()
    print("| benchmark_id | total_time_ms (mean ± sd) | tokenize ms | engine TTFT ms "
          "| decode ms/token | prefill scalar-tail tokens |")
    print("|---|---|---|---|---|---|")
    for cell in doc["cells"]:
        run = cell["run"]
        reps = [a for a in run["attempts"] if a["attempt"] != "warm-up"]
        mean = statistics.mean
        res = run["result"]
        ttft = mean(a["engine_ttft_ms"] for a in reps)
        engine = mean(a["engine_total_ms"] for a in reps)
        steps = reps[0]["completion_tokens"] - 1
        tail = reps[0]["engine_reply"].get("prefill_scalar_tail_tokens")
        print(f"| `{cell['benchmark']['benchmark_id']}` "
              f"| **{res['total_time_ms']:.0f} ± {res['total_time_ms_stddev']:.0f}** "
              f"| {mean(a['tokenize_ms'] for a in reps):.0f} | {ttft:.0f} "
              f"| {(engine - ttft) / steps:.1f} | {tail} |")


if __name__ == "__main__":
    main()
