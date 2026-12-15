#!/bin/bash
# E75 M5: deploy the retrieval gateway on the VM. Run ON THE VM.
# Prereqs (uploaded via scp first): bin/mt-retrieval-gateway, gateway.json,
# ranking.json, this script, mt-retrieval-gateway.service.
# NEVER prints or stores the token anywhere except token.env (0600).
set -eu
G=~/e75-gateway
mkdir -p "$G/bin"
cp ~/e75-deploy/gateway.json "$G/gateway.json"
if [ -f ~/e75-deploy/ranking.json ]; then cp ~/e75-deploy/ranking.json "$G/ranking.json"; fi
cp ~/e75-deploy/bin/mt-retrieval-gateway "$G/bin/mt-retrieval-gateway"
chmod 755 "$G/bin/mt-retrieval-gateway"
if [ -f "$G/token.env" ]; then
  chmod 600 "$G/token.env"
  TOK=$(sed -n 's/^MT_RETRIEVAL_TOKEN=//p' "$G/token.env")
  BTOK=$(sed -n 's/^MT_BACKEND_SECRET_BROWSERLESS=//p' "$G/token.env")
  echo "token.env already present (0600)"
else
  TOK=$("$G/bin/mt-retrieval-gateway" --gen-token)
  BTOK=$(openssl rand -hex 24)
  ( umask 077; printf 'MT_RETRIEVAL_TOKEN=%s\nMT_BACKEND_SECRET_BROWSERLESS=%s\n' "$TOK" "$BTOK" > "$G/token.env" )
  chmod 600 "$G/token.env"
  echo "token.env created (0600)"
fi
# inject the real backend secret into the VM-local gateway.json copy only
if [ -n "${BTOK:-}" ]; then sed -i "s/REDACTED-BENCH-TOKEN/$BTOK/g" "$G/gateway.json"; fi
if grep -q REDACTED-BENCH-TOKEN "$G/gateway.json"; then
  echo "ERROR: token placeholder not replaced in $G/gateway.json"; exit 1
fi
sudo cp ~/e75-deploy/mt-retrieval-gateway.service /etc/systemd/system/mt-retrieval-gateway.service
sudo systemctl daemon-reload
sudo systemctl enable --now mt-retrieval-gateway.service
sleep 2
systemctl --no-pager status mt-retrieval-gateway.service | head -6
echo "== listener =="
ss -ltn | grep 17450 || echo "NOT LISTENING"
echo "== healthz (no auth expected to work) =="
curl -s -m 5 http://127.0.0.1:17450/healthz; echo
echo "== prod untouched check =="
sha256sum /usr/local/etc/xray/config.json
ps aux | grep -E '[x]ray|[m]t-merge-server' | awk '{print $11, $12}'
