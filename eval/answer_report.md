# Answer quality

Run on 2026-12-08 12:33 against `gemini-3.5-flash-lite`: 20 answerable golden questions, 3 run(s) each, 60 answers in all. 0 answer(s) failed with an error; 0 answer(s) had a failed judge call. A question passes a run when the answer cites an expected document.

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

Below the pass label, among completed runs: the number of citations changed for 11 questions, and the share of cited sentences for 12.

## Totals across runs

| Check | Run 1 | Run 2 | Run 3 | Mean | Min | Max |
|---|---|---|---|---|---|---|
| Answers citing an expected document | 18/20 | 18/20 | 18/20 | 90.0% | 90.0% | 90.0% |
| Answers with at least one citation | 20/20 | 20/20 | 20/20 | 100.0% | 100.0% | 100.0% |
| Citations that point at an expected document | 41/45 | 42/48 | 44/49 | 89.5% | 87.5% | 91.1% |
| Sentences that carry a citation | 72/96 | 60/92 | 71/93 | 72.2% | 65.2% | 76.3% |
| Cited sentences with half their words in the cited passages | 71/72 | 58/60 | 71/71 | 98.4% | 96.7% | 100.0% |
| Judge: answer supported | 20/20 | 20/20 | 20/20 | 100.0% | 100.0% | 100.0% |
| Judge control: wrong passages rejected | 19/19 | 19/19 | 19/19 | 100.0% | 100.0% | 100.0% |

Markers pointing at no provided source (dropped), all runs: 0.

## Per question

One entry per run, in run order.

| Question | Label | Runs citing the expected document | Citations (expected) | Share of sentences cited | Judge |
|---|---|---|---|---|---|
| rb01 | stable pass | 3 of 3 | 2 (2), 1 (1), 1 (1) | 70%, 33%, 50% | Supported, Supported, Supported |
| rb03 | stable pass | 3 of 3 | 2 (2), 2 (2), 2 (2) | 100%, 100%, 100% | Supported, Supported, Supported |
| rb06 | stable pass | 3 of 3 | 2 (2), 2 (2), 3 (3) | 100%, 57%, 100% | Supported, Supported, Supported |
| rb09 | stable pass | 3 of 3 | 1 (1), 1 (1), 1 (1) | 75%, 75%, 75% | Supported, Supported, Supported |
| rb12 | stable fail | 0 of 3 | 3 (0), 5 (0), 4 (0) | 100%, 100%, 100% | Supported, Supported, Supported |
| rb15 | stable pass | 3 of 3 | 3 (3), 5 (5), 5 (5) | 67%, 58%, 67% | Supported, Supported, Supported |
| rb18 | stable pass | 3 of 3 | 1 (1), 1 (1), 1 (1) | 29%, 25%, 67% | Supported, Supported, Supported |
| rb20 | stable pass | 3 of 3 | 3 (3), 3 (3), 3 (3) | 75%, 80%, 50% | Supported, Supported, Supported |
| rb23 | stable pass | 3 of 3 | 2 (2), 2 (2), 3 (3) | 75%, 75%, 83% | Supported, Supported, Supported |
| rb26 | stable pass | 3 of 3 | 2 (2), 2 (2), 2 (2) | 100%, 100%, 100% | Supported, Supported, Supported |
| rb29 | stable pass | 3 of 3 | 4 (4), 4 (4), 5 (5) | 30%, 50%, 75% | Supported, Supported, Supported |
| rb32 | stable pass | 3 of 3 | 1 (1), 1 (1), 1 (1) | 100%, 100%, 100% | Supported, Supported, Supported |
| rb35 | stable pass | 3 of 3 | 3 (3), 3 (3), 3 (3) | 100%, 100%, 100% | Supported, Supported, Supported |
| rb38 | stable pass | 3 of 3 | 3 (3), 2 (2), 2 (2) | 100%, 100%, 50% | Supported, Supported, Supported |
| rb40 | stable pass | 3 of 3 | 2 (2), 2 (2), 3 (3) | 100%, 100%, 100% | Supported, Supported, Supported |
| rb43 | stable pass | 3 of 3 | 3 (3), 4 (4), 4 (4) | 100%, 38%, 83% | Supported, Supported, Supported |
| rb46 | stable pass | 3 of 3 | 4 (4), 4 (4), 3 (3) | 100%, 80%, 100% | Supported, Supported, Supported |
| rb49 | stable fail | 0 of 3 | 1 (0), 1 (0), 1 (0) | 50%, 50%, 33% | Supported, Supported, Supported |
| rb52 | stable pass | 3 of 3 | 2 (2), 2 (2), 1 (1) | 83%, 83%, 100% | Supported, Supported, Supported |
| nw02 | stable pass | 3 of 3 | 1 (1), 1 (1), 1 (1) | 100%, 100%, 100% | Supported, Supported, Supported |

## Limits

A small set, one model, a few runs in one sitting: a question that was stable here can still flip on another day. An "expected document" is the golden set's label, and another chapter can be an equally good source. The word check cannot tell a claim from its negation and penalises paraphrase. The judge is the same model that wrote the answers, which favours them. The client retries a failed model call before it counts as an error here.
