# Execution 78 — Updated VLESS Profile with New IP (35.209.130.153)

## Xray REALITY Server Configuration (unchanged, from /usr/local/etc/xray/config.json)
- UUID: 33d4d83c-ec5f-4799-b51d-5d70cc25504b
- Private Key: CI7F6xpaPgh6kJ0ZP8e9B-Smgi4i-n5663XQX9jrfnU
- Public Key: yyLP64gpNZCMb6xyK9HRroqE_1qd9o4UPD7DojpjYXk
- Short ID: 6b31f3a1
- SNI: youtube.com
- Flow: xtls-rprx-vision
- Transport: tcp
- Security: reality
- Port: 443
- Destination: youtube.com:443

## Updated VLESS URL (with new IP 35.209.130.153)

vless://33d4d83c-ec5f-4799-b51d-5d70cc25504b@35.209.130.153:443?security=reality&sni=youtube.com&fp=chrome&pbk=yyLP64gpNZCMb6xyK9HRroqE_1qd9o4UPD7DojpjYXk&sid=6b31f3a1&type=tcp&flow=xtls-rprx-vision#MultiTunnel-E78-GCP

## Previous VLESS URL (with old IP 35.208.224.233 - OBSOLETE)

vless://33d4d83c-ec5f-4799-b51d-5d70cc25504b@35.208.224.233:443?security=reality&sni=youtube.com&fp=chrome&pbk=yyLP64gpNZCMb6xyK9HRroqE_1qd9o4UPD7DojpjYXk&sid=6b31f3a1&type=tcp&flow=xtls-rprx-vision#MultiTunnel-E78-GCP-OLD

## Notes
- All REALITY parameters (private key, public key, short ID, SNI, UUID, flow) are UNCHANGED
- Only the IP address has changed: 35.208.224.233 to 35.209.130.153
- The server config at /usr/local/etc/xray/config.json is unchanged
- The Xray service is already running with this config on port 443
- Client applications must be updated to use the new IP

## Verification
Test the updated profile with a VLESS client:
1. Use the new VLESS URL above
2. Verify connection to Xray REALITY on 35.209.130.153:443
3. Confirm mt-merge-server connectivity via 127.0.0.1:7443 (server-side only)