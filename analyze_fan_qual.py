# Fan envelope qualification evidence analyzer. ASCII-only.
# Reads the newest target/fan-qual/fan-qual-*.jsonl and produces the
# qualification verdict table: per-duty settled rpm, stalls, clamps,
# restart behavior, and a recommended validated-envelope expansion.
import json, sys, glob, os
from collections import defaultdict

def main():
    files = sorted(glob.glob("target/fan-qual/fan-qual-*.jsonl"), key=os.path.getmtime)
    if not files:
        print("no evidence files")
        return 1
    path = files[-1]
    print(f"evidence: {path}")
    rows = []
    events = []
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if not line:
            continue
        try:
            rec = json.loads(line)
        except json.JSONDecodeError:
            continue
        if "phase" in rec:
            rows.append(rec)
        elif "event" in rec:
            events.append(rec)

    # group samples by (phase, duty_written)
    steps = defaultdict(list)
    order = []
    for r in rows:
        key = (r["phase"], r.get("duty_written"))
        if key not in steps:
            order.append(key)
        steps[key].append(r)

    print(f"{'phase':<10} {'duty':>5} {'rpm_settled':>11} {'rpm_min':>7} {'rpm_max':>7} {'zeros':>5} {'drift':>5} {'temp_max':>8}")
    verdicts = {}
    for key in order:
        phase, duty = key
        samples = steps[key]
        if duty is None:
            rpms = [s["rpm"] for s in samples if s.get("rpm") is not None]
            if rpms:
                print(f"{phase:<10} {'--':>5} {'%11d' % sorted(rpms)[-2] if len(rpms)>2 else rpms[-1] if rpms else 0:>11} {min(rpms):>7} {max(rpms):>7} {'--':>5} {'--':>5} {max((s.get('temp_c') or 0) for s in samples):>8}")
            continue
        rpms = [s["rpm"] for s in samples if s.get("rpm") is not None]
        zeros = sum(1 for x in rpms if x == 0)
        drift = sum(1 for s in samples if s.get("duty_read") is not None and s["duty_read"] != duty)
        temps = [s.get("temp_c") or 0 for s in samples]
        if rpms:
            srt = sorted(rpms)
            settled = srt[-2] if len(srt) >= 2 else srt[-1]
            print(f"{phase:<10} {duty:>5} {settled:>11} {min(rpms):>7} {max(rpms):>7} {zeros:>5} {drift:>5} {max(temps):>8}")
            verdicts[key] = dict(settled=settled, zeros=zeros, drift=drift, n=len(rpms))
        else:
            print(f"{phase:<10} {duty:>5} {'no-data':>11} {'':>7} {'':>7} {'--':>5} {drift:>5} {max(temps):>8}")

    print()
    print("events:")
    for e in events:
        print(f"  {e['event']}")
    print()

    # verdict logic
    up = [(d, verdicts[("up", d)]) for (ph, d) in verdicts if ph == "up"]
    down = [(d, verdicts[("down", d)]) for (ph, d) in verdicts if ph == "down"]
    up.sort()
    down.sort()
    if up:
        mono = all(up[i][1]["settled"] <= up[i+1][1]["settled"] + 150 for i in range(len(up)-1))
        print(f"up-sweep monotonic (150rpm tolerance): {mono}")
        clamp = [d for d, v in up if v["drift"] > len(samples)*0.5]
        if clamp:
            print(f"firmware clamp suspected at duties: {clamp}")
    if down:
        stall = [d for d, v in down if v["settled"] == 0 or v["zeros"] > 0]
        spinning = [d for d, v in down if v["settled"] > 0 and v["zeros"] == 0]
        if spinning:
            print(f"lowest duty sustaining rotation: {min(spinning)}")
        if stall:
            print(f"duties with stall evidence: {sorted(stall)}")
    restarts = [(d, verdicts[("restart", d)]) for (ph, d) in verdicts if ph == "restart"]
    for d, v in sorted(restarts):
        print(f"restart from 0 at duty {d}: {'RESTARTS' if v['settled'] > 0 else 'NO ROTATION'} (settled {v['settled']})")
    return 0

sys.exit(main())
