#!/bin/bash
# E75 durable campaign runner. Usage: run_campaign.sh <run-id> [candidate ...]
# Supervised by e75-campaign@.service (systemd) or runnable standalone.
# - unique campaign id, pid, start/end timestamps, exit status in
#   results/campaign-<id>.meta.json (atomic writes) and results/campaign-<id>.log
# - incremental results (bench.py appends with flush per record)
# - resume: E75_SKIP_EXISTING=1 skips candidates whose results already exist
set -u
ID="${1:?usage: run_campaign.sh <run-id> [candidates...]}}"
shift || true
cd /home/maniesh93/e75-bench
export E75_RUN_ID="$ID"
export E75_SKIP_EXISTING="${E75_SKIP_EXISTING:-0}"
mkdir -p results
LOG="results/campaign-${ID}.log"
echo "run_id=$ID pid=$$ started=$(date -Is) skip_existing=$E75_SKIP_EXISTING cmd=$*" >> "$LOG"
python3 campaign.py "$@" 2>&1 | tee -a "$LOG"
rc=${PIPESTATUS[0]}
echo "finished rc=$rc ended=$(date -Is)" >> "$LOG"
exit "$rc"
