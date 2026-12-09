# Judge against review labels

The judge's verdict for run 1 of each question, against the review label given to the same answer. The labels are a reviewer's reading of the answer against the passages it cites; only some were checked line by line, so they are review labels, not ground truth. 20 answers.

Agreement: 18 of 20.

| Judge \ Review label | supported | partly | unsupported |
|---|---|---|---|
| supported | 18 | 1 | 0 |
| partly | 0 | 0 | 0 |
| unsupported | 1 | 0 | 0 |

## Disagreements

| Question | Judge | Review label | Note |
|---|---|---|---|
| rb46 | Supported | partly | Says Mutex itself cannot be shared across threads on its own; the passages say Rc<Mutex> cannot be sent. Rest grounded. |
| rb49 | Unsupported | supported | Grounded abstention; does not answer (trait objects, ch18-02, never retrieved). |

## Grounded, but does it answer the question?

Answers that answer the question: 17 yes, 1 partly, 2 no, of 20. Of these, 3 were labelled supported and still did not fully answer it: rb12 (no), rb20 (partly), rb49 (no).

The judge checks whether the answer is supported by its passages, not whether it answers the question, so it cannot catch these.
