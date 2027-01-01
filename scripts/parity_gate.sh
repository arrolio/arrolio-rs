#!/usr/bin/env bash
# Consolidated wave-2 parity gate.
#
# Runs the reference/Rust parity, schema, conformance, determinism,
# performance, vertical/CJK, stream-protocol, AXF and visual-diff suites.
# Suites whose local reference fixtures are absent (for example OIML
# mn2pdf samples on CI) skip cleanly inside the test and report their
# status.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

GATES=(
  wave2_parity_gate
  layout_golden
  determinism_gate
  gates_2027
  pdf_conformance
  axf_extensions
  stream_protocol_goldens
  fop_vertical_cjk
  visual_diff
  compose
  oiml_parity
  performance_budget
)

for gate in "${GATES[@]}"; do
  if ! cargo test --offline -p arrolio --test "$gate" -- --nocapture; then
    echo "parity gate failed: $gate" >&2
    exit 1
  fi
done
echo "all wave-2 parity gates passed"
