# E76 §9 — resource protection (harness v2, campaign2.py / run_campaign2.sh)

Before any further browser testing, safe resource budgets are enforced by the
harness itself (not just policy):

- Sequential candidate testing (one candidate at a time; no simultaneous
  heavyweight services).
- Per-candidate deadline 1800s and global campaign deadline 5400s, enforced by
  watchdogs inside campaign2.py (on expiry: clean that candidate's resources,
  write atomic meta, abort with exit 2) plus an outer `timeout -k 30` belt in
  run_campaign2.sh. A campaign can no longer threaten VM availability.
- Container limits: --memory=700m --memory-swap=1500m --cpus=1.5
  --pids-limit=384 --shm-size=256m --tmpfs /tmp:rw,size=512m (pids + tmp
  caps added in v2; was memory/swap/cpu/shm only).
- Process-count limits: --pids-limit for containers; host playwright browsers
  are killed in per-candidate teardown (venv candidates); docker candidate
  browsers are namespace-isolated.
- Reliable teardown: every candidate runs in try/finally with _cleanup_resources
  (docker rm -f e75-*, kill wrapper pidfile, kill host playwright chromium,
  remove wrap log); recovery runs after teardown.
- Bounded log retention: wrap logs rotate at 2MB (*.1); results are incremental
  and never deleted; campaign meta is atomic (tmp+mv).
- Resource monitoring: free/df/vmstat snapshots recorded at candidate start/end
  (resource_start/resource_end) in campaign.jsonl for every run.
- Headroom: global deadline sized so SSH/Xray/OS/MultiTunnel keep headroom;
  the runner stops the campaign before it can starve them.

Scrapling campaign 8 (run via run_campaign2.sh + e75-campaign@.service):
- pinned env: pip install 'scrapling[fetchers]==0.5.4', `scrapling install`,
  playwright chromium; pip freeze -> requirements-scrapling.txt (regenerated;
  the manifest from E75 was not persisted because the VM stalled first).
- smoke before benchmarking: import set (scrapling, curl_cffi, playwright,
  playwright_blocker, patchright, browserforge, apify_fingerprint_datapoints,
  protego, anyio, click), browser start/stop, fixture fetch via
  scrapling_fetcher (stealth->fetcher ladder), resource check.
- resume, do not repeat campaigns 1-7: E75_SKIP_EXISTING=1 + results already
  present are skipped; run8 writes results/campaign-run8.* and results-run8/.
