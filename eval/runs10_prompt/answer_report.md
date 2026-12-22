# Answer quality

Run on 2026-12-22 10:26 against `gemini-3.5-flash-lite`: 20 answerable golden questions, 10 run(s) each, 200 answers in all. 0 answer(s) failed with an error; 0 answer(s) had a failed judge call. A question passes a run when the answer cites an expected document.

## Stability

| Label | Questions | Ids |
|---|---|---|
| stable pass | 19 | see below |
| stable fail | 0 | none |
| flaky | 1 | rb49 |
| incomplete | 0 | none |

Churn: 1 of 20 questions changed outcome between runs (rb49).
- Run 1 to run 2: fail to pass: none; pass to fail: none.
- Run 2 to run 3: fail to pass: none; pass to fail: none.
- Run 3 to run 4: fail to pass: none; pass to fail: rb49.
- Run 4 to run 5: fail to pass: rb49; pass to fail: none.
- Run 5 to run 6: fail to pass: none; pass to fail: none.
- Run 6 to run 7: fail to pass: none; pass to fail: none.
- Run 7 to run 8: fail to pass: none; pass to fail: none.
- Run 8 to run 9: fail to pass: none; pass to fail: none.
- Run 9 to run 10: fail to pass: none; pass to fail: rb49.

Below the pass label, among completed runs: the number of citations changed for 14 questions, and the share of cited sentences for 11.

## Totals across runs

| Check | Run 1 | Run 2 | Run 3 | Run 4 | Run 5 | Run 6 | Run 7 | Run 8 | Run 9 | Run 10 | Mean | Min | Max |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Answers citing an expected document | 20/20 | 20/20 | 20/20 | 19/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 19/20 | 99.0% | 95.0% | 100.0% |
| Answers with at least one citation | 20/20 | 20/20 | 20/20 | 19/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 19/20 | 99.0% | 95.0% | 100.0% |
| Citations that point at an expected document | 47/48 | 51/54 | 49/50 | 43/43 | 45/45 | 52/54 | 46/48 | 48/50 | 49/49 | 46/46 | 97.8% | 94.4% | 100.0% |
| Sentences that carry a citation | 62/83 | 65/95 | 67/88 | 62/86 | 66/94 | 78/106 | 68/93 | 70/92 | 70/92 | 63/91 | 73.0% | 68.4% | 76.1% |
| Cited sentences with half their words in the cited passages | 61/62 | 64/65 | 66/67 | 60/62 | 65/66 | 75/78 | 67/68 | 68/70 | 69/70 | 61/63 | 97.8% | 96.2% | 98.6% |
| Judge: answer supported | 20/20 | 20/20 | 19/20 | 19/19 | 20/20 | 20/20 | 20/20 | 19/20 | 20/20 | 19/19 | 99.0% | 95.0% | 100.0% |
| Judge control: wrong passages rejected | 19/19 | 19/19 | 19/19 | 18/18 | 19/19 | 19/19 | 19/19 | 19/19 | 19/19 | 18/18 | 100.0% | 100.0% | 100.0% |

Markers pointing at no provided source (dropped), all runs: 0.

## Per question

One entry per run, in run order.

| Question | Label | Runs citing the expected document | Citations (expected) | Share of sentences cited | Judge |
|---|---|---|---|---|---|
| rb01 | stable pass | 10 of 10 | 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 2 (2), 1 (1), 1 (1), 1 (1), 1 (1) | 50%, 25%, 50%, 50%, 50%, 70%, 50%, 40%, 50%, 50% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb03 | stable pass | 10 of 10 | 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb06 | stable pass | 10 of 10 | 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 3 (3), 3 (3), 3 (3) | 50%, 83%, 83%, 50%, 50%, 83%, 100%, 100%, 100%, 83% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb09 | stable pass | 10 of 10 | 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1) | 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb12 | stable pass | 10 of 10 | 3 (3), 5 (3), 4 (3), 3 (3), 3 (3), 4 (3), 4 (3), 4 (3), 3 (3), 3 (3) | 50%, 50%, 50%, 44%, 50%, 50%, 44%, 38%, 44%, 44% | Supported, Supported, Unsupported, Supported, Supported, Supported, Supported, Unsupported, Supported, Supported |
| rb15 | stable pass | 10 of 10 | 5 (5), 5 (5), 5 (5), 4 (4), 5 (5), 4 (4), 4 (4), 5 (5), 5 (5), 4 (4) | 55%, 55%, 55%, 57%, 54%, 50%, 57%, 50%, 58%, 50% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb18 | stable pass | 10 of 10 | 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 3 (3), 1 (1), 2 (2), 1 (1), 1 (1) | 100%, 25%, 67%, 100%, 67%, 75%, 75%, 75%, 67%, 67% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb20 | stable pass | 10 of 10 | 3 (3), 4 (4), 3 (3), 3 (3), 3 (3), 4 (4), 3 (3), 3 (3), 3 (3), 3 (3) | 75%, 80%, 75%, 75%, 80%, 80%, 75%, 75%, 75%, 75% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb23 | stable pass | 10 of 10 | 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2) | 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb26 | stable pass | 10 of 10 | 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb29 | stable pass | 10 of 10 | 4 (4), 4 (4), 5 (5), 3 (3), 4 (4), 4 (4), 4 (4), 4 (4), 3 (3), 4 (4) | 57%, 30%, 67%, 57%, 30%, 27%, 30%, 50%, 50%, 30% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb32 | stable pass | 10 of 10 | 2 (2), 2 (2), 3 (3), 2 (2), 1 (1), 1 (1), 3 (3), 1 (1), 2 (2), 1 (1) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb35 | stable pass | 10 of 10 | 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb38 | stable pass | 10 of 10 | 3 (3), 3 (3), 2 (2), 2 (2), 2 (2), 3 (3), 2 (2), 2 (2), 2 (2), 3 (3) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb40 | stable pass | 10 of 10 | 2 (2), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb43 | stable pass | 10 of 10 | 3 (3), 5 (5), 3 (3), 3 (3), 3 (3), 4 (4), 3 (3), 2 (2), 4 (4), 3 (3) | 100%, 100%, 86%, 100%, 100%, 86%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb46 | stable pass | 10 of 10 | 4 (4), 4 (4), 5 (5), 4 (4), 3 (3), 4 (4), 4 (4), 4 (4), 5 (5), 5 (5) | 100%, 100%, 86%, 83%, 100%, 100%, 100%, 80%, 100%, 86% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb49 | flaky | 8 of 10 | 3 (2), 2 (1), 1 (1), 0 (0), 1 (1), 2 (1), 2 (1), 2 (1), 1 (1), 0 (0) | 100%, 100%, 100%, n/a, 100%, 88%, 100%, 100%, 75%, n/a | Supported, Supported, Supported, -, Supported, Supported, Supported, Supported, Supported, - |
| rb52 | stable pass | 10 of 10 | 1 (1), 2 (2), 1 (1), 1 (1), 2 (2), 3 (3), 1 (1), 3 (3), 2 (2), 1 (1) | 80%, 83%, 80%, 83%, 80%, 83%, 80%, 88%, 83%, 83% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| nw02 | stable pass | 10 of 10 | 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |

## Agent traces

200 answers traced, 0 ended in an error (left out of the counts below). The full traces, with every query and chunk id, are in the JSON trace file.

| Model calls per answer | Answers |
|---|---|
| 1 | 170 |
| 2 | 27 |
| 3 | 3 |

| Stop reason | Answers |
|---|---|
| Answered | 198 |
| MaxSteps | 2 |

The model searched again in 30 of 200 answers (33 extra searches). Of those searches, 30 returned an expected document, 20 returned one that the earlier searches had not, and 33 put a new chunk in the prompt.

Tokens per answer, mean (lowest to highest): 2362 (1597 to 8795) prompt, 128 (31 to 314) completion.

### Answers that did not cite an expected document

Where the expected document was lost, counted over the runs of each question.

| Question | Expected | Where it was lost |
|---|---|---|
| rb49 | rust-book/ch18-02-trait-objects.md | 2 run(s): reached the model, not cited |

## Limits

A small set, one model, a few runs in one sitting: a question that was stable here can still flip on another day. An "expected document" is the golden set's label, and another chapter can be an equally good source. The word check cannot tell a claim from its negation and penalises paraphrase. The judge is the same model that wrote the answers, which favours them. The client retries a failed model call before it counts as an error here.
