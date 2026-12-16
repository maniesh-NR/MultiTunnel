# E79 reconciliation

Both VM Campaign 8 result artifacts were read without replaying tests. Each had 47 rows: 40 serial positive, four concurrent static and three negative controls. All positive trials were labeled warm. No rows carried nonempty resource samples. The optimized trials used loopback fixtures; the small timings are not Internet or production-load measurements.

| Operation | E78 median ms; successes | E79 v5 median ms; successes |
| --- | ---: | ---: |
| HTML | 10473.8; 5/5 | 16.4; 5/5 |
| JSON | 4771.5; 5/5 | 34.4; 5/5 |
| XML | 19267.9; 5/5 | 9.6; 5/5 |
| Long | 34516.6; 0/5 | 11.2; 5/5 internal-marker only |
| Extract | 20991.6; 5/5 | 5.0; 5/5 |
| JS | 4317.7; 5/5 | 4701.5; 5/5 |
| Redirect | 25414.4; 5/5 | 2031.8; 0/5 |
| Screenshot | 23445.4; 0/5 | 4435.4; 0/5 |
| Concurrent HTML | 45690.1; 0/4 | 75.5; 4/4 |

The long case's baseline included HTTP 200 with a missing marker; a timeout was not established. The optimized marker was checked before wrapper truncation; caller delivery was capped at 200,000 characters despite the source being about 560 KB. JSON and XML category success does not prove native response types or full content fidelity. Serial JS worked; concurrent JS failure was observed in a separate trial but the cause was not instrumented. The wrapper did not implement screenshot payloads. The loopback redirect denial is expected SSRF protection.

The experimental loopback wrapper is not authenticated MCP acceptance. M5 gateway, outstanding M7 boundary checks, Companion hardware and non-Codex ChatGPT invocation remain unverified. No backend promotion, Docker reactivation, or browser load rerun was performed. The prior fastCRW security rejection stands.
