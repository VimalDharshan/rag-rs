# Answer quality

Run on 2026-12-09 05:43 against `gemini-3.5-flash-lite`: 20 answerable golden questions, 10 run(s) each, 200 answers in all. 0 answer(s) failed with an error; 0 answer(s) had a failed judge call. A question passes a run when the answer cites an expected document.

## Stability

| Label | Questions | Ids |
|---|---|---|
| stable pass | 18 | see below |
| stable fail | 2 | rb12, rb49 |
| flaky | 0 | none |
| incomplete | 0 | none |

Churn: 0 of 20 questions changed outcome between runs (none).
- Run 1 to run 2: fail to pass: none; pass to fail: none.
- Run 2 to run 3: fail to pass: none; pass to fail: none.
- Run 3 to run 4: fail to pass: none; pass to fail: none.
- Run 4 to run 5: fail to pass: none; pass to fail: none.
- Run 5 to run 6: fail to pass: none; pass to fail: none.
- Run 6 to run 7: fail to pass: none; pass to fail: none.
- Run 7 to run 8: fail to pass: none; pass to fail: none.
- Run 8 to run 9: fail to pass: none; pass to fail: none.
- Run 9 to run 10: fail to pass: none; pass to fail: none.

Below the pass label, among completed runs: the number of citations changed for 12 questions, and the share of cited sentences for 12.

## Totals across runs

| Check | Run 1 | Run 2 | Run 3 | Run 4 | Run 5 | Run 6 | Run 7 | Run 8 | Run 9 | Run 10 | Mean | Min | Max |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Answers citing an expected document | 18/20 | 18/20 | 18/20 | 18/20 | 18/20 | 18/20 | 18/20 | 18/20 | 18/20 | 18/20 | 90.0% | 90.0% | 90.0% |
| Answers with at least one citation | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 100.0% | 100.0% | 100.0% |
| Citations that point at an expected document | 44/48 | 43/46 | 43/49 | 41/46 | 40/45 | 43/47 | 38/44 | 38/43 | 42/47 | 44/48 | 89.8% | 86.4% | 93.5% |
| Sentences that carry a citation | 68/94 | 70/98 | 66/84 | 68/88 | 63/88 | 71/98 | 58/83 | 58/78 | 58/82 | 62/84 | 73.2% | 69.9% | 78.6% |
| Cited sentences with half their words in the cited passages | 68/68 | 68/70 | 65/66 | 67/68 | 63/63 | 71/71 | 57/58 | 56/58 | 58/58 | 62/62 | 98.9% | 96.6% | 100.0% |
| Judge: answer supported | 19/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 19/20 | 99.0% | 95.0% | 100.0% |
| Judge control: wrong passages rejected | 18/19 | 19/19 | 18/19 | 18/19 | 19/19 | 19/19 | 18/19 | 19/19 | 18/19 | 19/19 | 97.4% | 94.7% | 100.0% |

Markers pointing at no provided source (dropped), all runs: 0.

## Per question

One entry per run, in run order.

| Question | Label | Runs citing the expected document | Citations (expected) | Share of sentences cited | Judge |
|---|---|---|---|---|---|
| rb01 | stable pass | 10 of 10 | 2 (2), 1 (1), 1 (1), 1 (1), 1 (1), 2 (2), 1 (1), 1 (1), 1 (1), 1 (1) | 55%, 25%, 25%, 50%, 25%, 78%, 50%, 50%, 50%, 50% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb03 | stable pass | 10 of 10 | 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb06 | stable pass | 10 of 10 | 2 (2), 2 (2), 3 (3), 2 (2), 2 (2), 3 (3), 2 (2), 2 (2), 2 (2), 2 (2) | 100%, 100%, 100%, 100%, 100%, 100%, 50%, 80%, 80%, 83% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb09 | stable pass | 10 of 10 | 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1) | 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb12 | stable fail | 0 of 10 | 3 (0), 2 (0), 5 (0), 4 (0), 4 (0), 3 (0), 5 (0), 4 (0), 4 (0), 3 (0) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb15 | stable pass | 10 of 10 | 4 (4), 4 (4), 5 (5), 4 (4), 4 (4), 5 (5), 3 (3), 3 (3), 5 (5), 5 (5) | 50%, 50%, 50%, 60%, 54%, 62%, 58%, 58%, 50%, 83% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb18 | stable pass | 10 of 10 | 1 (1), 3 (3), 2 (2), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1) | 67%, 33%, 100%, 29%, 67%, 22%, 100%, 100%, 67%, 67% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb20 | stable pass | 10 of 10 | 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3) | 75%, 75%, 100%, 75%, 75%, 75%, 60%, 75%, 75%, 75% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb23 | stable pass | 10 of 10 | 3 (3), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2) | 83%, 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75%, 75% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb26 | stable pass | 10 of 10 | 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb29 | stable pass | 10 of 10 | 4 (4), 4 (4), 3 (3), 4 (4), 3 (3), 4 (4), 3 (3), 4 (4), 5 (5), 4 (4) | 30%, 30%, 57%, 50%, 23%, 30%, 30%, 30%, 33%, 30% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb32 | stable pass | 10 of 10 | 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb35 | stable pass | 10 of 10 | 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 2 (2), 3 (3), 3 (3) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb38 | stable pass | 10 of 10 | 2 (2), 2 (2), 3 (3), 2 (2), 2 (2), 2 (2), 3 (3), 2 (2), 2 (2), 3 (3) | 83%, 100%, 100%, 100%, 100%, 100%, 80%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb40 | stable pass | 10 of 10 | 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 2 (2), 3 (3), 3 (3), 3 (3) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb43 | stable pass | 10 of 10 | 3 (3), 3 (3), 3 (3), 3 (3), 3 (3), 2 (2), 2 (2), 2 (2), 3 (3), 4 (4) | 57%, 83%, 67%, 86%, 100%, 80%, 83%, 100%, 83%, 62% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb46 | stable pass | 10 of 10 | 4 (4), 4 (4), 4 (4), 4 (4), 4 (4), 4 (4), 4 (4), 4 (4), 4 (4), 4 (4) | 100%, 86%, 100%, 100%, 100%, 100%, 100%, 100%, 80%, 83% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| rb49 | stable fail | 0 of 10 | 1 (0), 1 (0), 1 (0), 1 (0), 1 (0), 1 (0), 1 (0), 1 (0), 1 (0), 1 (0) | 50%, 67%, 50%, 50%, 50%, 50%, 50%, 50%, 100%, 50% | Unsupported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Unsupported |
| rb52 | stable pass | 10 of 10 | 3 (3), 2 (2), 1 (1), 2 (2), 2 (2), 2 (2), 2 (2), 2 (2), 1 (1), 2 (2) | 100%, 86%, 80%, 83%, 80%, 80%, 80%, 80%, 80%, 83% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |
| nw02 | stable pass | 10 of 10 | 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1), 1 (1) | 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100%, 100% | Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported, Supported |

## Agent traces

200 answers traced, 0 ended in an error (left out of the counts below). The full traces, with every query and chunk id, are in the JSON trace file.

| Model calls per answer | Answers |
|---|---|
| 1 | 200 |

| Stop reason | Answers |
|---|---|
| Answered | 200 |

The model searched again in 0 of 200 answers (0 extra searches). Of those searches, 0 returned an expected document, 0 returned one that the earlier searches had not, and 0 put a new chunk in the prompt.

Tokens per answer, mean (lowest to highest): 1825 (1563 to 2001) prompt, 117 (31 to 300) completion.

### Answers that did not cite an expected document

Where the expected document was lost, counted over the runs of each question.

| Question | Expected | Where it was lost |
|---|---|---|
| rb12 | rust-book/ch04-03-slices.md | 10 run(s): never retrieved |
| rb49 | rust-book/ch18-02-trait-objects.md | 10 run(s): never retrieved |

## Limits

A small set, one model, a few runs in one sitting: a question that was stable here can still flip on another day. An "expected document" is the golden set's label, and another chapter can be an equally good source. The word check cannot tell a claim from its negation and penalises paraphrase. The judge is the same model that wrote the answers, which favours them. The client retries a failed model call before it counts as an error here.
