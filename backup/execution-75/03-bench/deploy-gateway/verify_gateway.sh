#!/bin/bash
# E75 M7: live security-acceptance probes against the gateway. Run ON THE VM.
# The token is read from token.env in-process; never echoed.
set -u
B=http://127.0.0.1:17450
TOK=$(sed -n 's/^MT_RETRIEVAL_TOKEN=//p' ~/e75-gateway/token.env)
AUTH="Authorization: Bearer $TOK"
pass=0; fail=0
check() { # name expected actual
  if [ "$2" = "$3" ]; then echo "PASS $1 ($3)"; pass=$((pass+1)); else echo "FAIL $1 (want $2 got $3)"; fail=$((fail+1)); fi
}
code() { curl -s -o /dev/null -w '%{http_code}' -m 20 "$@"; }
body() { curl -s -m 60 "$@"; }

echo "--- auth ---"
check "healthz-noauth-200" 200 "$(code $B/healthz)"
check "mcp-noauth-401" 401 "$(code -X POST $B/mcp -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"ping"}')"
check "mcp-badtoken-401" 401 "$(code -X POST $B/mcp -H 'content-type: application/json' -H 'Authorization: Bearer wrong' -d '{"jsonrpc":"2.0","id":1,"method":"ping"}')"
check "fetch-noauth-401" 401 "$(code -X POST $B/fetch -d '{}')"

echo "--- ssrf policy (terminal, no fallback) ---"
r=$(body -X POST $B/fetch -H "$AUTH" -H 'content-type: application/json' -d '{"url":"http://169.254.169.254/latest/meta-data","operation":"html","allow_fallback":true}')
echo "metadata: $r" | head -c 300; echo
case "$r" in *PolicyDenied*|*policy*) echo "PASS metadata-denied"; pass=$((pass+1));; *) echo "FAIL metadata-denied"; fail=$((fail+1));; esac
r=$(body -X POST $B/fetch -H "$AUTH" -H 'content-type: application/json' -d '{"url":"http://10.128.0.2/","operation":"html","allow_fallback":true}')
echo "private-ens4: $r" | head -c 300; echo
case "$r" in *PolicyDenied*|*policy*) echo "PASS private-denied"; pass=$((pass+1));; *) echo "FAIL private-denied"; fail=$((fail+1));; esac
r=$(body -X POST $B/fetch -H "$AUTH" -H 'content-type: application/json' -d '{"url":"http://2130706433/","operation":"html"}')
echo "numeric-ip: $r" | head -c 300; echo
case "$r" in *PolicyDenied*|*policy*) echo "PASS numeric-ip-denied"; pass=$((pass+1));; *) echo "FAIL numeric-ip-denied"; fail=$((fail+1));; esac

echo "--- terminal destination outcome (no circumvention) ---"
r=$(body -X POST $B/fetch -H "$AUTH" -H 'content-type: application/json' -d '{"url":"http://127.0.0.1:18500/status/500","operation":"html","allow_fallback":true}')
echo "origin-500: $r" | head -c 400; echo
case "$r" in *DestinationDenied*|*denied*) echo "PASS origin-500-terminal"; pass=$((pass+1));; *) echo "FAIL origin-500-terminal"; fail=$((fail+1));; esac

echo "--- allowlisted fixture fetch (ladder may fall back) ---"
r=$(body -X POST $B/fetch -H "$AUTH" -H 'content-type: application/json' -d '{"url":"http://127.0.0.1:18500/static.html","operation":"html","allow_fallback":true}')
echo "fixture-static: $r" | head -c 500; echo
case "$r" in *FIXTURE-STATIC-OK*|*"backend"*) echo "PASS fixture-fetch"; pass=$((pass+1));; *) echo "FAIL fixture-fetch"; fail=$((fail+1));; esac

echo "--- mcp surface ---"
r=$(body -X POST $B/mcp -H "$AUTH" -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}')
echo "$r" | head -c 300; echo
case "$r" in *webpage_fetch*webpage_backends*|*webpage_fetch*) echo "PASS tools-list"; pass=$((pass+1));; *) echo "FAIL tools-list"; fail=$((fail+1));; esac
r=$(body $B/admin/backends -H "$AUTH")
echo "$r" | head -c 300; echo
case "$r" in *"ranking"*|*backends*) echo "PASS admin-backends"; pass=$((pass+1));; *) echo "FAIL admin-backends"; fail=$((fail+1));; esac

echo "--- prod untouched ---"
X=$(sha256sum /usr/local/etc/xray/config.json | cut -d' ' -f1)
check "xray-config-sha" "2725ccb6" "${X:0:8}"
systemctl is-active xray >/dev/null && { echo "PASS xray-active"; pass=$((pass+1)); } || { echo "FAIL xray-active"; fail=$((fail+1)); }
systemctl is-enabled mt-merge-server >/dev/null 2>&1 && s=enabled || s=disabled
echo "mt-merge-server unit: $s (E74 left it OFF/disabled)"
pgrep -f mt-merge-server >/dev/null && echo "mt-merge-server RUNNING" || echo "mt-merge-server not running (as E74 left it)"

echo "=============================="
echo "M7 verify: pass=$pass fail=$fail"
