# Execution 82 — Credential Rotation, Hosted CI and Live Endurance Acceptance

Continue MultiTunnel E81 from the sealed state.

**Critical pre-work:** The exposed VLESS UUID and REALITY private key are still live. Obtain explicit owner authorization for credential rotation before any production changes.

**A. Credential rotation (owner-authorized only):**
1. Generate new REALITY key pair on server
2. Generate new VLESS UUID and Short ID
3. Update server Xray config with new credentials
4. Update authorized client profiles with new credentials
5. Verify replacement connectivity (client ↔ server)
6. Revoke old credentials
7. Confirm old credentials rejected
8. Document rollback path and verify it doesn't silently re-enable the old credential
9. Keep raw evidence local only; never publish new credentials

**B. Protected integration (no credential changes):**
1. Create the missing PR from `fix/e80-session-recovery` to `main`
2. Verify head `fe4f94f664a0c672b20eb61a1d7cfb2f871422cc`
3. Wait for hosted CI 4/4 (Windows tests, Ubuntu tests, lint, cross-check)
4. Request independent Kilo review of final head
5. Resolve any material findings
6. Use expected-head protected merge
7. Verify post-merge main and post-merge CI
8. Verify main is unchanged if CI fails

**C. Candidate installation (after protected merge):**
1. Build candidate from merged main
2. Install on supported Windows client (preserve installed client and config)
3. Verify secure profile migration (same profile, no deletion/re-import)
4. Start durable 16-hour endurance campaign
5. Record elapsed time, proxy probes, SSH samples, resource trends, recovery events
6. At 16 hours: evaluate for continued 24/48-hour extension

**D. Live endurance testing:**
- Candidate baseline: 16 hours minimum
- If successful: extend to 24 hours, then 48 hours
- Record actual durations, not scheduled
- Report profile preservation, no reimports, no unintended unpinned connections
- Report kill-switch behavior during wait, teardown, exhaustion

**E. Secondary retrieval work (after tunnel acceptance):**
- Browser pool exhaustion, bounded queue, screenshot capability
- 20/27 M7 boundary tests outstanding
- ChatGPT plugin integration
- Docker backend feasibility

**F. Required closeout:**
- Credential containment: **UNRESOLVED** until rotation is authorized and executed
- Original incident trigger: **UNPROVEN**
- Live endurance: **NOT VERIFIED** until candidate runs
- Hosted CI: **NOT VERIFIED** until PR is created and CI passes

Do not publish a release. Preserve PR #19, unrelated stash, existing tags and branch protection.