#!/usr/bin/env bash
# Switches one defence off at a time (see crates/core/src/mutation.rs) and records which checks
# notice. Needs Qdrant and the ingested eval corpus for the smoke set. Debug build only.
#   scripts/mutation-check.sh [out.md]       (SMOKE_ONLY=1 skips the unit tests)
set -u
out="${1:-eval/mutation_report.md}"
cargo build -q --features mutations -p rag-rs || exit 2
bin=target/debug/rag-rs
switches="acl_off escape_off citation_off"
{
  echo "# Mutation check"
  echo
  echo "Each defence is switched off alone with \`RAGRS_MUTATE\` in a debug build with the \`mutations\` feature, which cannot be built in release. A check \"catches\" it if it fails. The baseline row has nothing switched off and every check must pass."
  echo
  echo "| Switched off | Smoke set | Unit tests | Tests that failed |"
  echo "|---|---|---|---|"
} > "$out"
for s in none $switches; do
  if [ "$s" = none ]; then unset RAGRS_MUTATE; else export RAGRS_MUTATE="$s"; fi
  start=$(date +%s)
  "$bin" smoke > /tmp/smoke.$$ 2>&1; smoke=$?
  smoke_secs=$(( $(date +%s) - start ))
  if [ -n "${SMOKE_ONLY:-}" ]; then : > /tmp/tests.$$; tests=0; else
    cargo test -q --workspace --features rag-rs/mutations -- --test-threads=1 > /tmp/tests.$$ 2>&1; tests=$?
  fi
  failed=$(sed -n '/^failures:$/,/^test result/p' /tmp/tests.$$ | grep -E '^    [a-z_:0-9]+$' | sed -E 's/^ +//' | sort -u | paste -sd, -)
  v() { if [ "$1" -eq 0 ]; then echo "passes"; else echo "FAILS"; fi; }
  if [ -n "${SMOKE_ONLY:-}" ]; then unit="not run"; failed="not run"; else unit=$(v $tests); fi
  echo "| $s | $(v $smoke) (${smoke_secs} s) | $unit | ${failed:-none} |" >> "$out"
  grep -E "^FAIL " /tmp/smoke.$$ | sed "s/^/  [$s] /"
done
rm -f /tmp/smoke.$$ /tmp/tests.$$
cat "$out"
