# Empty-answer fix: three-way comparison

Same 20 questions, 10 runs each, same model, steps, budgets and judge. `baseline` is `eval/runs10`; `prompt` is `eval/runs10_prompt` (search again before saying not found); `prompt + fix` adds an instruction on the last step and a fixed "could not find" line if the model still returns no text. All numbers are measured from the trace files and reports.

| (200 answers) | baseline | prompt | prompt + fix |
|---|---|---|---|
| empty answers | 0 | 2 | 0 |
| fallback line used | 0 | 0 | 0 |
| stopped at the step limit | 0 | 2 | 0 |
| answers with 2+ searches | 0 | 30 | 30 |
| extra searches | 0 | 33 | 37 |
| cite an expected document | 180 | 198 | 198 |
| rb12 cites expected (of 10) | 0 | 10 | 10 |
| rb49 cites expected (of 10) | 0 | 8 | 8 |
| judge: supported | 198 | 196 | 198 |
| judge: partial | 0 | 0 | 2 |
| judge: unsupported | 2 | 2 | 0 |
| judge: not judged | 0 | 2 | 0 |
| abstentions (phrase match, crude) | 9 | 0 | 0 |
| prompt tokens, mean | 1825 | 2362 | 2430 |
| prompt tokens, max | 2001 | 8795 | 8841 |
| completion tokens, mean | 117 | 128 | 130 |
| latency, median | not recorded | 1.0 s | 1.0 s |
| latency, mean | not recorded | 1.1 s | 1.1 s |
| latency, max | not recorded | 2.9 s | 3.0 s |

## Paired significance

Per-question means over 10 runs, 20 pairs. "survives" needs the bootstrap interval to exclude zero and the sign test p below 0.05. Larger is not better for tokens.

### baseline against prompt + fix

| Metric | baseline | prompt + fix | difference | interval | better / worse / same | sign p | verdict |
|---|---|---|---|---|---|---|---|
| cites an expected document | 0.900 | 0.990 | +0.090 | +0.000 to +0.230 | 2 / 0 / 18 | 0.500 | not significant |
| judge: supported | 0.990 | 0.990 | +0.000 | -0.030 to +0.030 | 1 / 1 / 18 | 1.000 | not significant |
| has a second search | 0.000 | 0.150 | +0.150 | +0.000 to +0.300 | 3 / 0 / 17 | 0.250 | not significant |
| prompt tokens | 1824.850 | 2429.985 | +605.135 | +34.000 to +1316.485 | 20 / 0 / 0 | 0.000 | survives |
| completion tokens | 117.070 | 129.595 | +12.525 | +1.200 to +26.590 | 13 / 7 / 0 | 0.263 | disputed |

### prompt against prompt + fix

| Metric | prompt | prompt + fix | difference | interval | better / worse / same | sign p | verdict |
|---|---|---|---|---|---|---|---|
| cites an expected document | 0.990 | 0.990 | +0.000 | +0.000 to +0.000 | 0 / 0 / 20 | 1.000 | not significant |
| judge: supported | 0.980 | 0.990 | +0.010 | -0.020 to +0.040 | 2 / 1 / 17 | 1.000 | not significant |
| has a second search | 0.150 | 0.150 | +0.000 | +0.000 to +0.000 | 0 / 0 / 20 | 1.000 | not significant |
| prompt tokens | 2362.370 | 2429.985 | +67.615 | +0.000 to +202.680 | 3 / 0 / 17 | 0.250 | not significant |
| completion tokens | 128.290 | 129.595 | +1.305 | -4.365 to +6.105 | 13 / 6 / 1 | 0.167 | not significant |

