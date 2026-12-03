"""Offline CI fixtures. Run with success, refused, or wrong-response.

stdout contains one schema-v1 report. Exit 0 means the application reply
matched, 1 means the synthetic connection or application check failed.
Timing and counters describe a fixed example, not measured performance.
"""
import argparse
import json
import sys

CASES = ("success", "refused", "wrong-response")


def fixture(case):
    if case not in CASES:
        raise ValueError("unknown case")
    replies = {"success": b'{"status":"ok"}', "wrong-response": b'{"status":"busy"}'}
    reply = replies.get(case)
    connected = int(reply is not None)
    ok = reply is not None and json.loads(reply) == {"status": "ok"}
    errors = {} if ok else {"application_mismatch" if connected else "connect": 1}
    report = dict(
        schema_version=1, version="0.4.0", target="ws://127.0.0.1/",
        behavior="flood-text", requested_connections=1, connect_concurrency=1,
        connect_timeout_seconds=1, write_timeout_seconds=1, close_timeout_seconds=1,
        max_message_bytes=1024, subprotocol=None, configured_duration_seconds=1,
        load_duration_seconds=1, elapsed_seconds=1, interrupted=False,
        payload_bytes=4, messages_per_second_per_connection=1,
        ping_interval_seconds=None, pong_timeout_seconds=None, attempted=1,
        connected=connected, peak_active=connected, active_at_end=0, completed=connected,
        cancelled_connects=0, not_attempted=0, messages_sent=connected,
        messages_received=connected, bytes_sent=4 * connected, bytes_received=len(reply or b""),
        pings_sent=0, pings_received=0, pongs_received=0, pongs_sent=0,
        pending_pings_at_stop=0, missed_send_slots=0, send_messages_per_second=connected,
        receive_messages_per_second=connected, ping_rtt=None, errors=errors,
        handshake=(dict(samples=1, min_ms=1, mean_ms=1, p50_ms=1, p95_ms=1,
                        p99_ms=1, max_ms=1) if connected else None),
    )
    return report, ok


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("case", choices=CASES)
    report, ok = fixture(parser.parse_args().case)
    print(json.dumps(report, sort_keys=True))
    sys.exit(0 if ok else 1)
