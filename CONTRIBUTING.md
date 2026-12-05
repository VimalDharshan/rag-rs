# Contributing

Issues and pull requests are welcome. This project is built in phases; check the README status
section before proposing a large feature.

Before opening a pull request, run:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Tests that need Qdrant are marked `#[ignore]`. Start the dependencies with
`docker compose -f docker/docker-compose.yml up -d` and run `cargo test --workspace -- --ignored`.

Guidelines:

- Keep public boundaries typed (serde, and schemars where LLM or tool output is involved).
- Only claim performance numbers you measured, and record hardware and versions with them.
- Use only public or original data in `eval/corpus/`. Never commit private documents.
- Record significant design decisions as a short file in `docs/adr/`.
