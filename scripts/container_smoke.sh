#!/usr/bin/env bash
# Build the same reduced diagnostic image on Docker and Podman.
set -euo pipefail
engine="${1:?pass docker or podman}"
case "$engine" in docker|podman) ;; *) exit 2 ;; esac
image=wsgator-diagnostics:test
"$engine" build -f Containerfile -t "$image" .
run=("$engine" run --rm --network=none --read-only --cap-drop=ALL --security-opt=no-new-privileges)
"${run[@]}" "$image" lab --json | python3 -c 'import json,sys;r=json.load(sys.stdin);assert r["scope"]=="built-in-loopback-only" and r["result"]=="pass"'
"${run[@]}" -v "$PWD/docs/examples:/reports:ro" "$image" check /reports/reference-report.json --max-errors 0
"${run[@]}" -v "$PWD/docs/examples:/reports:ro" "$image" recovery /reports/recovery-observations.json --json | python3 -c 'import json,sys; assert json.load(sys.stdin)=={"status":"recovered", "confirmed_at_ms":3000}'
"${run[@]}" -v "$PWD/docs/examples:/reports:ro" "$image" sse /reports/sample-event-stream.sse --json | python3 -c 'import json,sys;r=json.load(sys.stdin);assert r["summary"]["events"]==2 and r["summary"]["incomplete_block"] is True'
grpc_report="$(mktemp)"
trap 'rm -f "$grpc_report"' EXIT
grpc_status=0
"${run[@]}" -v "$PWD/docs/examples:/reports:ro" "$image" grpc /reports/sample-grpc-envelopes.bin --json >"$grpc_report" || grpc_status=$?
test "$grpc_status" -eq 1
python3 -c 'import json,sys;r=json.load(sys.stdin);assert r["summary"]["messages"]==2 and r["summary"]["issue"]=="truncated_payload"' <"$grpc_report"

"${run[@]}" -v "$PWD/docs/examples:/reports:ro" "$image" trend \
  /reports/reference-report.json /reports/regression-report.json \
  /reports/trend/recovered-latency-report.json --max-ping-p95-increase-pct 30 --json \
  | python3 -c 'import json,sys;r=json.load(sys.stdin);assert r["verdict"]=="pass" and r["worst_comparable_run"]==2'

"${run[@]}" -v "$PWD/docs/examples:/reports:ro" "$image" trend \
  /reports/reference-report.json /reports/regression-report.json --html \
  | python3 -c 'import sys;s=sys.stdin.read();assert s.startswith("<!doctype html>") and "+30.00%" in s and "127.0.0.1" not in s'

if "${run[@]}" "$image" silent; then
  echo "diagnostic image unexpectedly exposed a load command" >&2
  exit 1
else
  rc=$?
  [[ "$rc" == 2 ]] || exit "$rc"
fi
if "${run[@]}" "$image" probe --url ws://example.invalid; then
  echo "diagnostic probe accepted non-loopback plaintext" >&2
  exit 1
else
  rc=$?
  [[ "$rc" == 2 ]] || exit "$rc"
fi
echo "$engine diagnostic image: build, isolation, loopback and read-only reports passed."
