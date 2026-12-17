# Execution 81 — Credential Exposure Assessment

## Exposed Credential Classes (E78/E79 Public Backups)

| Credential Class | E78 Location | E79 Location | Status |
| --- | --- | --- | --- |
| **VLESS UUID** | `VLESS-profile-new-IP.md`, `E78-baseline.md` | `E79-baseline.md` | **ACTIVE** — matches currently installed client profile |
| **REALITY Private Key** | `VLESS-profile-new-IP.md`, `E78-baseline.md` | Not directly replicated | **ACTIVE** — server private key for REALITY handshake |
| **REALITY Public Key** | `VLESS-profile-new-IP.md`, `E78-baseline.md` | `E79-baseline.md` | **ACTIVE** — derived from private key |
| **Short ID** | `VLESS-profile-new-IP.md`, `E78-baseline.md` | `E79-baseline.md` | **ACTIVE** — 6b31f3a1 |
| **SNI** | `VLESS-profile-new-IP.md`, `E78-baseline.md` | `E79-baseline.md` | **ACTIVE** — youtube.com |
| **Complete VLESS URLs** | `VLESS-profile-new-IP.md` (both IPs) | Not replicated | **ACTIVE** — contain all above |
| **Server IPs** | Both 35.208.224.233 and 35.209.130.153 | 35.209.130.153 | Historical + current |
| **SSH Identity Path** | `E78-baseline.md` | `E79-baseline.md` | Local path only, not key material |

## Verification of Active Credential Match

Local active profile (from `%APPDATA%\MultiTunnel\profiles.json`) contains UUID `33d4d83c-ec5f-4799-b51d-5d70cc25504b`, which matches the UUID published in E78/E79 backups exactly.

Generated engine configurations (local `%APPDATA%\MultiTunnel\state\engine-xray-gc--*.json` and `engine-xray-gcp--*.json`) contain:
- UUID: `33d4d83c-ec5f-4799-b51d-5d70cc25504b`
- Address: `35.209.130.153`
- Port: 443
- REALITY public key: `yyLP64gpNZCMb6xyK9HRroqE_1qd9o4UPD7DojpjYXk`
- Short ID: `6b31f3a1`
- SNI: `youtube.com`
- Flow: `xtls-rprx-vision`

These match the E78/E79 published material exactly.

## Exposure Timeline

| Date | Event |
| --- | --- |
| 2026-12-15 | E78 backup pushed containing full credential set |
| 2026-12-16 | E79 backup pushed (descends from E78, inherits exposure) |
| 2026-12-16 | Exposure confirmed by local profile comparison |

## Credential Classes NOT Exposed

- REALITY private key was published (server-side) — this is the critical exposure
- SSH private key (`GCP_PK.key`) was NOT published — only local path referenced
- GCP service account credentials — NOT published
- GitHub tokens — NOT published
- Browser cookies — NOT published
- MCP bearer tokens — NOT published (MCP not yet deployed)

## Impact Assessment

**Severity: CRITICAL**

- The REALITY private key allows any party to impersonate the server in a REALITY handshake
- The VLESS UUID allows any party to authenticate as a valid client
- Combined with the public IP (35.209.130.153), an attacker could:
  - Decrypt/intercept traffic if they can MITM the connection
  - Impersonate the server to clients
  - Impersonate a valid client to the server
- The SNI (youtube.com) and short ID provide additional handshake parameters

## Required Remediation (Owner Authorization Required)

1. **Generate new REALITY key pair** on server
2. **Generate new VLESS UUID** for client authentication
3. **Generate new Short ID**
4. **Update server Xray config** with new credentials
5. **Update authorized client profiles** with new credentials
6. **Verify replacement connectivity**
7. **Revoke old credentials** (remove from server config)
8. **Confirm old credentials rejected**

## Evidence Preservation

Raw E78/E79 backup commits (`588dd38`, `5b19dcd`) contain the exposed material and must not be copied into E81 or any future public backup. Sanitized summaries only.

Local copies of the affected files are preserved in `C:\Users\Maniesh\multitunnel-78-retrieval-gateway\` and `C:\Users\Maniesh\multitunnel-79-retrieval-gateway\` for forensic reference.