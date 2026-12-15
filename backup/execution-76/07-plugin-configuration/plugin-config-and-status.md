# E76 §14 — private ChatGPT MCP plugin: prepared configuration + status

Status (honest): local MCP protocol verification passed (gateway tools/list +
tools/call over the existing SSH port-forward, see SMOKE-E75.md and M7 probes).
This does NOT prove ChatGPT installed or invoked the plugin. No public exposure
was created: the gateway binds 127.0.0.1 only, and the E76 authorization does
not include publishing an unauthenticated/reachable retrieval endpoint (and the
hard NO-list bars unrestricted public proxies / external connectivity before
independent security acceptance). Therefore the plugin is PREPARED, not installed.

## Prepared connector configuration (private, owner-initiated)

Server URL: the gateway address as reached by the ChatGPT client — in the
private/owner-run topology this is either (a) a host-side SSH local forward to
the VM gateway (e.g. `ssh -L 17450:127.0.0.1:17450 maniesh93@<vm>` on a machine
that reaches ChatGPT's connector, or an owner-approved private tunnel), or
(b) an owner-approved authenticated reverse path once M7 independent acceptance
is complete. Do not expose 17450 directly.

Auth header: `Authorization: Bearer <MT_RETRIEVAL_TOKEN>` (the same token the
gateway was deployed with; stored in ~/e75-gateway/token.env 0600 on the VM).
Transport: Streamable HTTP POST /mcp (JSON-RPC 2.0). Tools: `webpage_fetch`
{url, operation, max_bytes, backend, allow_fallback} and `webpage_backends` {}.

## Exact remaining supported steps (owner interaction required)

1. On a client surface that supports custom MCP connectors (owner's ChatGPT
   account/plan; feature availability varies by surface/region), add a custom
   MCP connector/server with the URL from above and the bearer token as the
   auth credential.
2. Confirm the connector reaches the server (the connector will attempt
   initialize/tools/list). If the surface requires OAuth instead of a static
   bearer, an owner-approved authorization flow must be set up first — that is
   an infrastructure decision outside this execution's authorization.
3. Verify tool discovery shows webpage_fetch/webpage_backends, then invoke
   webpage_fetch on an owner-controlled fixture (e.g. the benchmark fixture
   via the owner-allowlisted path) and confirm the returned content/effective
   backend. Only after this is the plugin considered installed+invoked.
4. Keep the master toggle / client settings independent: the MCP gateway must
   work regardless of the MultiTunnel companion toggle (verified locally).

## Explicit non-claims

- Not installed/invoked in ChatGPT by this execution; no claim of tool
  discovery on any non-Codex surface has been observed.
- No unrestricted sandbox network access is claimed or created.
- The gateway remains loopback-only; external connectivity requires the
  owner-approved exposure + independent security acceptance (M7) first.
