# What wsGator exercises

A **client behavior** describes the socket conversation, a **load profile**
describes how work changes over time, and an **assertion** determines what
passing means. Changing one does not automatically cover another.

| Dimension | Present | Useful next coverage |
| --- | --- | --- |
| Idle connections | `silent` holds sockets and handles control traffic | Compare idle connection accounting with the local fixture's observed count |
| Transport heartbeat | `ping-pong` reports RTT; `probe` checks one authorized service with verified TLS and one Pong | Controlled slow/missing responses in the local fixture; separate deadline failures from latency |
| Application messages | Paced text or binary sender; incoming traffic is counted | Add a bounded correctness check that understands replies; never infer business success from delivery counts |
| Application contract | `lab` covers happy path, wrong acknowledgement and wrong event on its fixed local fixture | Add a deterministic timeout case and verify close behavior separately |
| Profile shape | Flat, linear ramp, increasing steps; graceful drain is reported separately | Assess falling-step and quiet recovery semantics against controlled local/synthetic cases, without raising traffic limits |
| Session outcome | TLS validation, subprotocol, timeouts, early close, cancellation and exit codes | Make incomplete runs visibly distinct from genuine server failures; link each case to a fixture |
| Recovery evidence | `recovery` verifies consecutive healthy windows in a saved time series | Use comparable measurements; an unobserved window breaks the streak |
| Regression | `check`, `digest` and `inspect` on saved reports | Show coverage, sample counts and baseline comparability together; compare heartbeat and application data separately |

## Release-order decisions

1. **Correctness first:** a known answer on the bundled fixture is more
   valuable than another variant that only sends messages. Preserve the
   distinction between heartbeat and application latency.
2. **Recovery next:** first validate what “recovered” means in a bounded
   fixture or stored trace. A graceful drain is not a recovery measurement.
3. **Protocol breadth later:** use offline captures to evaluate SSE and gRPC
   reporting after WebSocket results, documentation and tests are coherent.

The host and traffic production limits are not benchmark claims. This matrix
does not propose unbounded amplification, distributed targets, or reconnect
storms. Verify any local scenarios without reaching external systems.
