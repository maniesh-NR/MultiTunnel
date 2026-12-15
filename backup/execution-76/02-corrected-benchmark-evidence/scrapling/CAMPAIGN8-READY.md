# Scrapling campaign 8 — readiness (E76 §7)

Pinned dependency set (per upstream PyPI metadata for scrapling 0.5.4, released
2026-12-13): `pip install 'scrapling[fetchers]==0.5.4'` brings click,
curl_cffi>=0.17.1, playwright>=1.64.1, playwright-blocker>=1.2.0,
patchright>=1.64.4, browserforge>=1.2.4, apify-fingerprint-datapoints>=0.17.0,
anyio>=4.14.0, protego>=0.7.0; base: lxml, cssselect, msgspec, tld, w3lib,
typing_extensions. Plus `scrapling install` for browser binaries + system deps,
and playwright chromium fallback install.

E75 runs 2-6 each hit exactly one missing module in the chain
(curl_cffi, playwright_blocker, patchright, browserforge); run7 was started but
never landed/fetched before the VM sshd stall. Campaign 8 executes the full
pinned set in one shot with the smoke gate, then the campaign, then verifies
exit status + artifacts via the durable runner meta (pid/start/end/exit,
incremental results, completion marker).

Commands (on the VM, after SSH recovery):
1. redeploy harness: bash ~/e75_deploy_bench.sh (installs campaign2.py +
   run_campaign2.sh too)
2. smoke: see the run8 script's import/browser/fixture smoke; expect
   IMPORT_SMOKE PASS and the fixture marker via the stealth->fetcher ladder
3. run: E75_SKIP_EXISTING=1 ./run_campaign2.sh run8 scrapling
4. verify: cat results/campaign-run8.meta.json (exit 0 / complete marker) and
   results/scrapling.jsonl warm records; archive to results-run8/
