# 0005: A fixed workflow with one bounded tool, not an open agent

Status: accepted

## Decision
Every question runs the same first steps: retrieve for the question as the caller, put the
chunks in the prompt under a token budget, and ask the model. The model may then call one typed
tool, `search_documents`, to look again. The loop is bounded by a maximum number of model calls,
a maximum number of completion tokens, and a wall-clock deadline. The last allowed call is made
without tools, so it has to answer.

## Why
- Retrieving first means the common case costs one model call and has predictable latency.
- A tool call is validated like any other input: the argument schema comes from a Rust type
  (serde plus schemars), unknown tools, unknown fields and bad values are rejected, and the
  model is told what was wrong instead of the call running.
- The limits are enforced by the code. Asking the model to stop is not a limit.

## Rules
- Tool searches run with the same principal as the question; the model cannot widen access.
- Retrieved text is escaped before it enters a `<source>` element and the system prompt says it
  is data. Tool results use the same format.
- Citations are numbers (`[1]`, `[1, 4]`) in the answer text. Only numbers that match a provided
  source become citations; the rest are counted and reported.
- When a limit is hit the stream still ends with a `done` event naming the stop reason.

## Limits
- The context budget uses a four-characters-per-token estimate.
- The citation check proves a cited number exists, not that the source supports the claim.
- Escaping and instructions reduce prompt-injection risk but do not prove its absence; adversarial
  test cases come in the governance phase.
