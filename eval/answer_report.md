# Answer quality

Run on 2026-12-08 07:41 against `gemini-3.5-flash-lite`: 20 answerable golden questions, one run each, 0 of them failed with an error and are left out below. Model output varies between runs.

## Deterministic checks

| Check | Result |
|---|---|
| Answers with at least one citation | 20/20 (100%) |
| Answers citing an expected document | 18/20 (90%) |
| Citations that point at an expected document | 42/47 (89%) |
| Markers pointing at no provided source (dropped) | 0 |
| Sentences that carry a citation | 66/89 (74%) |
| Cited sentences with half their words in the cited passages | 66/66 (100%) |

## Model judge

The same model that wrote the answers judged them, which favours them. Treat this as a smoke test, not a measurement of truth.

| Verdict | Answers |
|---|---|
| Supported | 20/20 (100%) |
| Partly supported | 0/20 (0%) |
| Unsupported | 0/20 (0%) |
| No usable reply | 0/20 (0%) |

Control: the judge was also shown each answer with the previous question's passages, which it should reject. It said unsupported for 18/19 (95%).

## Per question

| Question | Citations (expected) | Sentences cited / supported | Judge |
|---|---|---|---|
| rb01 | 1 (1) | 2/2 of 4 | Supported |
| rb03 | 2 (2) | 2/2 of 2 | Supported |
| rb06 | 2 (2) | 9/9 of 9 | Supported |
| rb09 | 1 (1) | 3/3 of 4 | Supported |
| rb12 | 4 (0) | 3/3 of 3 | Supported |
| rb15 | 5 (5) | 7/7 of 13 | Supported |
| rb18 | 1 (1) | 2/2 of 3 | Supported |
| rb20 | 3 (3) | 3/3 of 4 | Supported |
| rb23 | 2 (2) | 3/3 of 4 | Supported |
| rb26 | 2 (2) | 3/3 of 3 | Supported |
| rb29 | 4 (4) | 3/3 of 10 | Supported |
| rb32 | 1 (1) | 2/2 of 2 | Supported |
| rb35 | 2 (2) | 1/1 of 1 | Supported |
| rb38 | 2 (2) | 3/3 of 5 | Supported |
| rb40 | 3 (3) | 3/3 of 3 | Supported |
| rb43 | 4 (4) | 6/6 of 6 | Supported |
| rb46 | 5 (5) | 4/4 of 4 | Supported |
| rb49 | 1 (0) | 1/1 of 2 | Supported |
| rb52 | 1 (1) | 4/4 of 5 | Supported |
| nw02 | 1 (1) | 2/2 of 2 | Supported |

## Limits

A small set, one run, one model. An "expected document" is the golden set's label, and another chapter can be an equally good source. The word check cannot tell a claim from its negation and penalises paraphrase.
