#!/bin/bash
# E76 durable campaign runner v2 (resource-protected, §9). Usage:
#   run_campaign2.sh <run-id> [candidate ...]
# Belt-and-suspenders: internal watchdogs in campaign2.py + this outer `timeout`
# (kill after global deadline + 60s grace). Incremental results + atomic meta
# preserved; resume via E75_SKIP_EXISTING=1 (skip candidates with results).
set -u
ID="${1:?usage: run_campaign2.sh <run-id> [candidates...]}}"
shift || true
cd /home/maniesh93/e75-bench
export E75_RUN_ID="$ID"
export E75_SKIP_EXISTING="${E75_SKIP_EXISTING:-0}"
export E75_GLOBAL_DEADLINE_S="${E75_GLOBAL_DEADLINE_S:-5400}"
export E75_CAND_DEADLINE_S="${E75_CAND_DEADLINE_S:-1800}"
mkdir -p results
LOG="results/campaign-${ID}.log"
echo "run_id=$ID pid=$$ started=$(date -Is) skip_existing=$E75_SKIP_EXISTING cmd=$* global_deadline=$E75_GLOBAL_DEADLINE_S cand_deadline=$E75_CAND_DEADLINE_S" >> "$LOG"
# outer belt: hard kill the whole runner after global deadline + grace
timeout -k 30 $((E75_GLOBAL_DEADLINE_S + 60)) \
  python3 campaign2.py "$@" >> "$LOG" 2>&1
rc=$?
echo "finished rc=$rc ended=$(date -Is)" >> "$LOG"
exit "$rc"
