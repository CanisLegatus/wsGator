#!/usr/bin/env bash
# A no-network walkthrough using synthetic saved files.
set -euo pipefail
app="${1:-target/debug/wsgator}"
fixture=docs/examples
"$app" digest "$fixture/regression-report.json" --baseline "$fixture/reference-report.json"
if "$app" check "$fixture/regression-report.json" \
    --policy "$fixture/ci-thresholds.json" --baseline "$fixture/reference-report.json"; then
  echo "Expected the sample regression to fail its policy." >&2
  exit 1
else
  rc=$?
  [[ "$rc" == 1 ]] || exit "$rc"
fi
"$app" metrics "$fixture/regression-report.json" | awk '/^wsgator_ping_rtt_(samples|p95_seconds) / {print}'
echo 'Expected regression flagged: p95 increased from 40 ms to 52 ms (+30%).'
