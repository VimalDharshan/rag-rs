"""Compares two ten-run answer evaluations (baseline vs a prompt change).

    python eval/runs10_prompt/compare.py eval/runs10 eval/runs10_prompt > eval/runs10_prompt/comparison.md

Reads answer_traces.json and answer_report.md from each folder. Paired by question: every number
that is tested is a per-question mean over the ten runs. Percentile bootstrap (10,000 resamples of
the 20 questions, fixed seed) and an exact two-sided sign test, as in eval/significance.md.
"""
import json, random, re, sys
from math import comb

base, new = sys.argv[1], sys.argv[2]

def load(folder):
    traces = json.load(open(f"{folder}/answer_traces.json", encoding="utf-8"))
    report = open(f"{folder}/answer_report.md", encoding="utf-8").read()
    judge = {}
    table = report.split("## Per question")[1].split("## Agent traces")[0]
    for line in table.splitlines():
        cells = [c.strip() for c in line.strip("|").split("|")]
        if len(cells) >= 6 and cells[0] not in ("Question", "") and not cells[0].startswith("-"):
            judge[cells[0]] = [v.strip() for v in cells[-1].split(",")]
    for t in traces:
        t["judge"] = judge[t["id"]][t["run"] - 1]
        exp = set(t["expected_sources"])
        t["passed"] = any(c["source"] in exp for c in t["cited"])
        t["n_searches"] = len(t["searches"])
    return traces

ABSTAIN = re.compile(
    r"(could not|couldn't|cannot|can't|unable to|did not|didn't) find|not (mention|contain|cover|provide|address)ed?|"
    r"(do|does) not (mention|contain|cover|provide|address)|no (information|mention)", re.I)

A, B = load(base), load(new)
ids = list(dict.fromkeys(t["id"] for t in A))

def per_q(rows, f):
    out = {}
    for i in ids:
        vals = [f(t) for t in rows if t["id"] == i]
        out[i] = sum(vals) / len(vals)
    return out

def mean(xs):
    xs = list(xs)
    return sum(xs) / len(xs)

def paired(fa, fb):
    d = [fb[i] - fa[i] for i in ids]
    rng = random.Random(17)
    boots = sorted(mean(rng.choice(d) for _ in d) for _ in range(10000))
    lo, hi = boots[249], boots[9749]
    wins, losses = sum(x > 1e-12 for x in d), sum(x < -1e-12 for x in d)
    n = wins + losses
    p = 1.0 if n == 0 else min(1.0, 2 * sum(comb(n, k) for k in range(0, min(wins, losses) + 1)) / 2 ** n)
    return mean(d), lo, hi, wins, losses, p

def row(name, f):
    fa, fb = per_q(A, f), per_q(B, f)
    d, lo, hi, w, l, p = paired(fa, fb)
    verdict = "survives" if (lo > 0 or hi < 0) and p < 0.05 else ("disputed" if (lo > 0 or hi < 0) or p < 0.05 else "not significant")
    return f"| {name} | {mean(fa.values()):.3f} | {mean(fb.values()):.3f} | {d:+.3f} | {lo:+.3f} to {hi:+.3f} | {w} / {l} / {len(ids) - w - l} | {p:.3f} | {verdict} |"

out = []
P = out.append
P("# Prompt change against the baseline\n")
P(f"Baseline `{base}` and `{new}`: the same 20 questions, 10 runs each, same model, steps, budgets and judge; only the system-prompt rule about not finding an answer differs. Every number below is measured from the two trace files and reports.\n")

P("## Second searches\n")
P("| | baseline | new prompt |\n|---|---|---|")
for name, rows in (("answers with 2 or more searches", lambda r: sum(t["n_searches"] >= 2 for t in r)),
                   ("extra searches in total", lambda r: sum(t["n_searches"] - 1 for t in r)),
                   ("answers stopped at the step limit (MaxSteps)", lambda r: sum(t["stop"] == "max_steps" or t["stop"] == "MaxSteps" for t in r))):
    P(f"| {name} (of 200) | {rows(A)} | {rows(B)} |")
P("\nAnswers with a second search, per question (of 10 runs):\n")
P("| Question | baseline | new prompt |\n|---|---|---|")
for i in ids:
    a = sum(t["n_searches"] >= 2 for t in A if t["id"] == i)
    b = sum(t["n_searches"] >= 2 for t in B if t["id"] == i)
    if a or b:
        P(f"| {i} | {a} | {b} |")
P("\n(questions not listed: 0 in both)\n")

P("## rb49 and rb12, run by run\n")
for q in ("rb49", "rb12"):
    exp = next(t["expected_sources"] for t in A if t["id"] == q)
    P(f"**{q}** (expected `{exp[0]}`). `+` cites it, `-` does not; `S` = a second search ran; judge verdict in brackets.\n")
    for label, rows in (("baseline", A), ("new prompt", B)):
        cells = []
        for t in sorted((t for t in rows if t["id"] == q), key=lambda t: t["run"]):
            cells.append(("+" if t["passed"] else "-") + ("S" if t["n_searches"] >= 2 else "") + f"[{t['judge'][0]}]")
        P(f"- {label}: " + " ".join(cells))
    found = sum(1 for t in B if t["id"] == q and any(c["source"] in exp for s in t["searches"] for c in s["retrieved"]))
    P(f"- new prompt, runs in which the expected document was retrieved by some search: {found} of 10\n")

P("## Overall\n")
def share(rows, f): return sum(map(f, rows)) / len(rows)
P("| | baseline | new prompt |\n|---|---|---|")
P(f"| answers citing an expected document | {sum(t['passed'] for t in A)}/200 | {sum(t['passed'] for t in B)}/200 |")
P(f"| judge: supported | {sum(t['judge'] == 'Supported' for t in A)}/200 | {sum(t['judge'] == 'Supported' for t in B)}/200 |")
P(f"| judge: not judged (no citation) | {sum(t['judge'] == '-' for t in A)} | {sum(t['judge'] == '-' for t in B)} |")
P(f"| empty answers (no text at all) | {sum(not t['answer'].strip() for t in A)} | {sum(not t['answer'].strip() for t in B)} |")
P(f"| judge: partial / unsupported | {sum(t['judge'] == 'Partial' for t in A)} / {sum(t['judge'] == 'Unsupported' for t in A)} | {sum(t['judge'] == 'Partial' for t in B)} / {sum(t['judge'] == 'Unsupported' for t in B)} |")
P(f"| abstentions (answer text matches a \"could not find / does not mention\" phrase) | {sum(bool(ABSTAIN.search(t['answer'])) for t in A)} | {sum(bool(ABSTAIN.search(t['answer'])) for t in B)} |")
P(f"| prompt tokens per answer, mean (min to max) | {mean(t['prompt_tokens'] for t in A):.0f} ({min(t['prompt_tokens'] for t in A)} to {max(t['prompt_tokens'] for t in A)}) | {mean(t['prompt_tokens'] for t in B):.0f} ({min(t['prompt_tokens'] for t in B)} to {max(t['prompt_tokens'] for t in B)}) |")
P(f"| completion tokens per answer, mean (min to max) | {mean(t['completion_tokens'] for t in A):.0f} ({min(t['completion_tokens'] for t in A)} to {max(t['completion_tokens'] for t in A)}) | {mean(t['completion_tokens'] for t in B):.0f} ({min(t['completion_tokens'] for t in B)} to {max(t['completion_tokens'] for t in B)}) |")
lat = sorted(t.get("elapsed_ms", 0) for t in B)
P(f"| latency per answer, new run only (the baseline recorded none) | not recorded | median {lat[len(lat)//2]/1000:.1f} s, mean {mean(lat)/1000:.1f} s, max {lat[-1]/1000:.1f} s |")
two = [t.get("elapsed_ms", 0) for t in B if t["n_searches"] >= 2]
one = [t.get("elapsed_ms", 0) for t in B if t["n_searches"] < 2]
P(f"| latency, new run: one search / two or more | | {mean(one)/1000:.1f} s mean ({len(one)} answers) / {mean(two)/1000:.1f} s mean ({len(two)} answers) |")
P("\nThe abstention count is a phrase match on the answer text, so it can miss a refusal in other words and can match a sentence that only mentions that something is not in a passage.\n")

P("## Paired comparison\n")
P("Each question's value is its mean over the 10 runs; the 20 questions are the pairs. Interval: percentile bootstrap, 10,000 resamples of the questions (Python random, seed 17; eval/significance.md uses a different generator, same method). Sign test: exact, two-sided, over the questions whose value changed. \"survives\" needs both to agree.\n")
P("| Metric (per-question mean) | baseline | new prompt | difference | interval | better / worse / same | sign p | verdict |\n|---|---|---|---|---|---|---|---|")
P(row("cites an expected document", lambda t: t["passed"]))
P(row("judge: supported", lambda t: t["judge"] == "Supported"))
P(row("has a second search", lambda t: t["n_searches"] >= 2))
P(row("prompt tokens", lambda t: t["prompt_tokens"]).replace("| 0.", "| 0."))
P(row("completion tokens", lambda t: t["completion_tokens"]))
P("\nFor the two token rows \"better / worse\" only counts which side is larger; larger is not better. The token rows show cost, not quality.\n")
print("\n".join(out))
