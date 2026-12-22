# Prompt change against the baseline

Baseline `eval/runs10` and `eval/runs10_prompt`: the same 20 questions, 10 runs each, same model, steps, budgets and judge; only the system-prompt rule about not finding an answer differs. Every number below is measured from the two trace files and reports.

## Second searches

| | baseline | new prompt |
|---|---|---|
| answers with 2 or more searches (of 200) | 0 | 30 |
| extra searches in total (of 200) | 0 | 33 |
| answers stopped at the step limit (MaxSteps) (of 200) | 0 | 2 |

Answers with a second search, per question (of 10 runs):

| Question | baseline | new prompt |
|---|---|---|
| rb12 | 0 | 10 |
| rb20 | 0 | 10 |
| rb49 | 0 | 10 |

(questions not listed: 0 in both)

## rb49 and rb12, run by run

**rb49** (expected `rust-book/ch18-02-trait-objects.md`). `+` cites it, `-` does not; `S` = a second search ran; judge verdict in brackets.

- baseline: -[U] -[S] -[S] -[S] -[S] -[S] -[S] -[S] -[S] -[U]
- new prompt: +S[S] +S[S] +S[S] -S[-] +S[S] +S[S] +S[S] +S[S] +S[S] -S[-]
- new prompt, runs in which the expected document was retrieved by some search: 10 of 10

**rb12** (expected `rust-book/ch04-03-slices.md`). `+` cites it, `-` does not; `S` = a second search ran; judge verdict in brackets.

- baseline: -[S] -[S] -[S] -[S] -[S] -[S] -[S] -[S] -[S] -[S]
- new prompt: +S[S] +S[S] +S[U] +S[S] +S[S] +S[S] +S[S] +S[U] +S[S] +S[S]
- new prompt, runs in which the expected document was retrieved by some search: 10 of 10

## Overall

| | baseline | new prompt |
|---|---|---|
| answers citing an expected document | 180/200 | 198/200 |
| judge: supported | 198/200 | 196/200 |
| judge: not judged (no citation) | 0 | 2 |
| empty answers (no text at all) | 0 | 2 |
| judge: partial / unsupported | 0 / 2 | 0 / 2 |
| abstentions (answer text matches a "could not find / does not mention" phrase) | 9 | 0 |
| prompt tokens per answer, mean (min to max) | 1825 (1563 to 2001) | 2362 (1597 to 8795) |
| completion tokens per answer, mean (min to max) | 117 (31 to 300) | 128 (31 to 314) |
| latency per answer, new run only (the baseline recorded none) | not recorded | median 1.0 s, mean 1.1 s, max 2.9 s |
| latency, new run: one search / two or more | | 1.0 s mean (170 answers) / 1.9 s mean (30 answers) |

The abstention count is a phrase match on the answer text, so it can miss a refusal in other words and can match a sentence that only mentions that something is not in a passage.

## Paired comparison

Each question's value is its mean over the 10 runs; the 20 questions are the pairs. Interval: percentile bootstrap, 10,000 resamples of the questions (Python random, seed 17; eval/significance.md uses a different generator, same method). Sign test: exact, two-sided, over the questions whose value changed. "survives" needs both to agree.

| Metric (per-question mean) | baseline | new prompt | difference | interval | better / worse / same | sign p | verdict |
|---|---|---|---|---|---|---|---|
| cites an expected document | 0.900 | 0.990 | +0.090 | +0.000 to +0.230 | 2 / 0 / 18 | 0.500 | not significant |
| judge: supported | 0.990 | 0.980 | -0.010 | -0.030 to +0.000 | 0 / 1 / 19 | 1.000 | not significant |
| has a second search | 0.000 | 0.150 | +0.150 | +0.000 to +0.300 | 3 / 0 / 17 | 0.250 | not significant |
| prompt tokens | 1824.850 | 2362.370 | +537.520 | +34.000 to +1127.725 | 20 / 0 / 0 | 0.000 | survives |
| completion tokens | 117.070 | 128.290 | +11.220 | -0.830 to +26.430 | 11 / 9 / 0 | 0.824 | not significant |

For the two token rows "better / worse" only counts which side is larger; larger is not better. The token rows show cost, not quality.

