"""Compares three ten-run answer evaluations: baseline, the prompt change, and the prompt change with
the empty-answer fix.

    python eval/runs10_prompt_fix/compare.py > eval/runs10_prompt_fix/comparison.md

Run from the repository root. Reads answer_traces.json and answer_report.md from each folder. Paired
by question: every tested number is a per-question mean over the ten runs. Percentile bootstrap
(10,000 resamples of the 20 questions, fixed seed) and an exact two-sided sign test.
"""
import json, random, re
from math import comb

FOLDERS = [("baseline", "eval/runs10"), ("prompt", "eval/runs10_prompt"), ("prompt + fix", "eval/runs10_prompt_fix")]
FALLBACK = "I could not find this in the available documents."

def load(folder):
    traces = json.load(open(f"{folder}/answer_traces.json", encoding="utf-8"))
    report = open(f"{folder}/answer_report.md", encoding="utf-8").read()
    judge = {}
    table = report.split("## Per question")[1].split("## Agent traces")[0]
    for line in table.splitlines():
        cells = [c.strip() for c in line.strip("|").split("|")]
        if len(cells) >= 6 and cells[0] not in ("Question", "") and not cells[0].startswith("-"):
            judge[cells[0]] = [v.strip() for v in cells[-1].split(",")]
    failed = sum(bool(t.get("error")) for t in traces)
    if failed:
        raise SystemExit(f"{folder}: {failed} answer(s) failed with an error; nothing to compare")
    for t in traces:
        t["judge"] = judge[t["id"]][t["run"] - 1]
        exp = set(t["expected_sources"])
        t["passed"] = any(c["source"] in exp for c in t["cited"])
        t["n"] = len(t["searches"])
    return traces

ABSTAIN = re.compile(
    r"(could not|couldn't|cannot|can't|unable to|did not|didn't) find|not (mention|contain|cover|provide|address)ed?|"
    r"(do|does) not (mention|contain|cover|provide|address)|no (information|mention)", re.I)

D = [(name, load(f)) for name, f in FOLDERS]
ids = list(dict.fromkeys(t["id"] for t in D[0][1]))
mean = lambda xs: (lambda l: sum(l) / len(l))(list(xs))

def per_q(rows, f):
    return {i: mean(f(t) for t in rows if t["id"] == i) for i in ids}

def paired(rows_a, rows_b, f):
    fa, fb = per_q(rows_a, f), per_q(rows_b, f)
    d = [fb[i] - fa[i] for i in ids]
    rng = random.Random(17)
    boots = sorted(mean(rng.choice(d) for _ in d) for _ in range(10000))
    lo, hi = boots[249], boots[9749]
    w, l = sum(x > 1e-12 for x in d), sum(x < -1e-12 for x in d)
    n = w + l
    p = 1.0 if n == 0 else min(1.0, 2 * sum(comb(n, k) for k in range(min(w, l) + 1)) / 2 ** n)
    out, sig = (lo > 0 or hi < 0), p < 0.05
    verdict = "survives" if out and sig else ("disputed" if out or sig else "not significant")
    return f"| {mean(fa.values()):.3f} | {mean(fb.values()):.3f} | {mean(d):+.3f} | {lo:+.3f} to {hi:+.3f} | {w} / {l} / {len(ids) - n} | {p:.3f} | {verdict} |"

P = print
P("# Empty-answer fix: three-way comparison\n")
P("Same 20 questions, 10 runs each, same model, steps, budgets and judge. `baseline` is `eval/runs10`; `prompt` is `eval/runs10_prompt` (search again before saying not found); `prompt + fix` adds an instruction on the last step and a fixed \"could not find\" line if the model still returns no text. All numbers are measured from the trace files and reports.\n")

def table(rows):
    P("| (200 answers) | " + " | ".join(n for n, _ in D) + " |")
    P("|---|" + "---|" * len(D))
    for name, f in rows:
        P(f"| {name} | " + " | ".join(str(f(r)) for _, r in D) + " |")
    P("")

def lat(r, f):
    v = sorted(t.get("elapsed_ms", 0) for t in r)
    if not any(v):
        return "not recorded"
    return f"{f(v)/1000:.1f} s"

def q_count(q, key):
    return lambda r: sum(key(t) for t in r if t["id"] == q)

table([
    ("empty answers", lambda r: sum(not t["answer"].strip() for t in r)),
    ("fallback line used", lambda r: sum(t["answer"].strip() == FALLBACK for t in r)),
    ("stopped at the step limit", lambda r: sum(t["stop"] == "max_steps" for t in r)),
    ("answers with 2+ searches", lambda r: sum(t["n"] >= 2 for t in r)),
    ("extra searches", lambda r: sum(t["n"] - 1 for t in r)),
    ("cite an expected document", lambda r: sum(t["passed"] for t in r)),
    ("rb12 cites expected (of 10)", q_count("rb12", lambda t: t["passed"])),
    ("rb49 cites expected (of 10)", q_count("rb49", lambda t: t["passed"])),
    ("judge: supported", lambda r: sum(t["judge"] == "Supported" for t in r)),
    ("judge: partial", lambda r: sum(t["judge"] == "Partial" for t in r)),
    ("judge: unsupported", lambda r: sum(t["judge"] == "Unsupported" for t in r)),
    ("judge: not judged", lambda r: sum(t["judge"] == "-" for t in r)),
    ("abstentions (phrase match, crude)", lambda r: sum(bool(ABSTAIN.search(t["answer"])) for t in r)),
    ("prompt tokens, mean", lambda r: f"{mean(t['prompt_tokens'] for t in r):.0f}"),
    ("prompt tokens, max", lambda r: max(t["prompt_tokens"] for t in r)),
    ("completion tokens, mean", lambda r: f"{mean(t['completion_tokens'] for t in r):.0f}"),
    ("latency, median", lambda r: lat(r, lambda v: v[len(v) // 2])),
    ("latency, mean", lambda r: lat(r, mean)),
    ("latency, max", lambda r: lat(r, max)),
])

P("## Paired significance\n")
P("Per-question means over 10 runs, 20 pairs. \"survives\" needs the bootstrap interval to exclude zero and the sign test p below 0.05. Larger is not better for tokens.\n")
for a, b in ((0, 2), (1, 2)):
    P(f"### {D[a][0]} against {D[b][0]}\n")
    P(f"| Metric | {D[a][0]} | {D[b][0]} | difference | interval | better / worse / same | sign p | verdict |")
    P("|---|---|---|---|---|---|---|---|")
    for name, f in (("cites an expected document", lambda t: t["passed"]),
                    ("judge: supported", lambda t: t["judge"] == "Supported"),
                    ("has a second search", lambda t: t["n"] >= 2),
                    ("prompt tokens", lambda t: t["prompt_tokens"]),
                    ("completion tokens", lambda t: t["completion_tokens"])):
        P(f"| {name} " + paired(D[a][1], D[b][1], f))
    P("")
