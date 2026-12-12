EXECUTION 68 - POST-RELEASE TRANSPORT HARDENING: FINAL REPORT
================================================================
Verdict: COMPLETE WITH DEFERRALS - Verified hardening integrated; independent residual items deferred

A. Executive verdict
---------------------
R1 pending-pump termination defect confirmed by deterministic red tests and
corrected (in-pump level-triggered termination races preserving RST
teardown); independent re-review GO. R6 regression coverage completed
(exact charge length, carrier replacement during pending, real-waker).
R2 blackout behavior characterized with a new deterministic test. R4
linger failure now observable. R3 trust boundary documented (D40), no wire
change. R5 remains UNRESOLVED test-only (diagnosability improved; no
production change). Hardening merged via PR #23 with hosted CI green;
S26/S29 remain CLOSED; v0.20.0 tag/release untouched. GitHub backup
verified by readback. S7 feasibility assessed (bounded native component,
design/spike only recommended; license premise in ROADMAP is wrong -
upstream Xray-core is MPL-2.0 per THIRD_PARTY_NOTICES, not MIT/Apache as
variously stated in-repo). Ranked backlog + Execution 69 prompt prepared.

B. Repository and checkpoint integrity
----------------------------------------
E67 checkpoint verified (manifest 7A1334C4..., 39/39). Start main
e5373ca0fb86b33ff9fe7abcca64c8746e4b8178; final main
f3e4f6f6b531b74bb390da694f71eaccd11d6820 (tree
c791b40fc6bf7339c3c0ed4e47c823c2b9044606). Stash 138433ec intact. E68
checkpoint multitunnel-checkpoint-68-residual-hardening: verified initial
bundle (13 records) and final bundle (verify-okay in 04-roadmap).

C. R1 pending-pump termination - CORRECTED AND VERIFIED
----------------------------------------------------------
Defect: daemon session_pump awaited the opposite pump with no
termination exit; a pump parked in target read (after clean half-close)
or target write (non-reading target) pinned the session task forever.
Red (pre-fix, both tests Elapsed timeouts): termination_while_down_pump_
blocked_in_target_read_ends_the_pump,
termination_while_up_pump_blocked_in_target_write_ends_the_pump
(01-diagnosis/r1-red.log).
Fix (a116f31): Session.terminated watch (level-triggered) set in
finish_close; each pump races its target I/O against it (level check
first) and exits via its own abortive path - socket-half ownership stays
with the up pump, so truncated streams still RST (proven by the existing
truncated_forward test plus a new RST assertion in the blocked-write
termination test). An orchestration-abort design was built first, caught
by a workspace regression (FIN instead of RST) and independent review
NO-GO, and replaced by this in-pump design before commit; re-review GO.
Green 3/3 repetitions of the R1+truncated group; full lib 70/70.
Residual note: down pump's send_data().await is not raced against
termination (pre-existing; rescued by up-exit abort path).

D. R2 carrier-blackout characterization - REGRESSION PROTECTION ADDED
-----------------------------------------------------------------------
blackout_then_restore_delivers_tail_and_clean_close: total blackout strands
the tail during close flush; carrier restored inside grace replays it;
clean CLOSE(Eof) only after cumulative ACK; session reaped. Permanent
blackout still ends in CLOSE(Error) at grace expiry (E58 test) and no
delivery to an unreachable peer is claimed. No deadline/wire change.

E. R3 Frame Kind trust boundary - CHARACTERIZED AND DOCUMENTED
------------------------------------------------------------------
DECISIONS D40 (docs commit 58f5073): deployment trust model (loopback merge
port behind REALITY edge; client carriers prove liveness via verify
PING/PONG), validated surface (unknown-kind decode rejection, unadmitted-ACK
rejection, caps/backlog bounds) vs unenforced surface (kind direction/state
not checked in dispatch; lying-peer false ACK undetectable within the
model). No wire/protocol change; enforcement deferred as future hardening
requiring coordinated client+daemon update.

F. R4 SO_LINGER observability - CORRECTED (observability) AND VERIFIED
-------------------------------------------------------------------------
abort_target now tracing::warn!s on setsockopt failure instead of
discarding it (terminal semantics unchanged; RST never claimed as
guaranteed). Success seam pinned by abort_target_arms_zero_linger_on_a_
live_socket (get via socket2 linger()). Failure branch has no portable
seam; covered by inspection + existing reset regressions.

G. R5 SOCKS timing investigation - UNRESOLVED (test-only)
-------------------------------------------------------------
Historical signature (probe erring at 185-327ms vs 350ms floor) remains
mechanistically unproven; isolated passes do not establish cause.
Only change: the elapsed assertion now prints the probe error text for
diagnosability. No production budget, assertion strength, or retry
changes. Tracked for future reproduction with the new diagnostics.

H. R6 charge-length, replacement and real-waker coverage - REGRESSION PROTECTION ADDED
-----------------------------------------------------------------------------------------
R6a: slot_acceptance now asserts queued == assigned == exact framed length
(header+payload), not mere positivity.
R6b: pending_reservation_recovers_by_repiking_a_replaced_carrier - reserve
pending on full carrier A, slot replaced by generation-2 B, A channel
closes; acceptance lands on B only (B charged exactly, A charged 0, frame
tagged generation 2, admitted exactly once, nothing admitted while pending).
R6c: real_waker_completion_without_repolling - noop-waker poll parks, then a
spawned real-waker task completes on capacity release with its own count and
exactly one wire payload; no manual repolling.

I. Independent final-source review
-------------------------------------
Separate subagent ses_d967901c7ffesCHLHY2LjvmIJl (03-review/independent-review.txt):
round 1 NO-GO solely on F-1 (orchestration abort would FIN instead of RST);
redesign implemented per its prescription; round 2 GO with F-1 resolved by
construction, watch lost-wakeup analysis PASS, one non-blocking residual
(down send_data not raced) and two applied suggestions (docs wording,
RST assertion in blocked-write test). Direct lead-authored tests were not
relabeled independent.

J. Actual native and hosted validation
----------------------------------------
Native (hardening tree): fmt 0, diff-check 0, clippy -D warnings 0,
workspace tests 627 passed / 0 failed (621 baseline + 6 new: 2xR1, R2, R6b,
R6c, linger-seam), release build 0, --version still 0.20.0, GUI smoke ok.
Hosted: PR #23 run 48933720058 required 4/4 success; post-merge main run
48963169846 4/4 success. Linux local not run (hosted Ubuntu is the gate).

K. Complete current PR inventory
-----------------------------------
Open: exactly 1 - #19 (draft, head c103f1d, unchanged since E67; re-verified
by Track C/D subagent ses_d96c3bca0ffeFPdoccZTkGlpvR). Merged: 20 total
incl. #20/#21/#22/#23. Closed-unmerged: #1 historical.

L. PR dispositions and integration outcomes
---------------------------------------------
#19: DIAGNOSTIC OR EXPERIMENTAL (unchanged from E67; Wedge A/B analysis
already salvaged to main via #22). Not merged, not closed; preserved.
#23 (feat/post-release-transport-hardening a116f31+f45779b+58f5073):
MERGE-READY pattern executed - merged as f3e4f6f... with expected-head
safeguard under reconciled policy (0 approvals required, checks green).
No other PRs existed to integrate.

M. Final main and integrated tree identities
----------------------------------------------
Main f3e4f6f6b531b74bb390da694f71eaccd11d6820, tree
c791b40fc6bf7339c3c0ed4e47c823c2b9044606. Ancestry: e5373ca (PR#22) ->
a116f31 -> f45779b -> 58f5073 -> merge. v0.20.0 tag (f74be59d... -> a95ff83)
unchanged and distinct from development main, as intended.

N. GitHub backup branch, commits and independent readback
------------------------------------------------------------
Branch backup/execution-68 (from e5373ca): c6cfeff (preflight+R1 diagnosis),
149551c (release/PR/validation evidence), plus the finalization commit
carrying this report (id in 05-receipt.txt). Readback: independent fetch +
archive extraction; milestone-2 verified 14/14 files hash-equal (CRLF-
normalized); final readback recorded in the receipt. Text evidence only -
no bundles, secrets, binaries, or stash contents uploaded; local bundles
remain the protected copies. Repo is public; payloads were screened to
logs/reports/patches with no credentials.

O. S26 and S29 closure status
-------------------------------
S26 CLOSED, S29 CLOSED (unchanged; E68 hardening does not reopen either).

P. Native REALITY feasibility and proposed design requirements
-----------------------------------------------------------------
Track C/D subagent assessment (04-roadmap/S7-FEASIBILITY-AND-BACKLOG.md):
current engine dependence is already bounded (VLESS x REALITY x TCP x
xtls-rprx-vision only; hardcoded config; one Xray child + loopback SOCKS
per adapter), so a bounded native Outbound behind LinkFactory with engine
fallback is a contained spike. Complete native core rejected for now:
hand-rolled REALITY/TLS-1.3 auth interop with stock unpinned servers,
external crypto review + fuzzing, unproven perf vs Go Xray vision.
CRITICAL correction: repo docs state Xray-core license inconsistently
(ROADMAP "MIT-licensed" vs README Apache-2.0 vs THIRD_PARTY_NOTICES MPL-2.0
matching upstream) - any port must be clean-room under MPL-2.0 constraints;
do not port on the MIT premise. Design-stage scope + 8 acceptance criteria
(interop, capability/fallback, S24 bind-heal + payload-probe parity,
transport suite, bench gates, security review) are in the report.
Recommendation: bounded native component, design/spike stage only;
production stays on ManagedEngine.

Q. Ranked remaining feature backlog
-------------------------------------
1. Engine log rotation (spawn-time; append-only logs today) - low risk.
2. Listener max_conns (unbounded accept spawn today).
3. Single-instance guard (sysproxy snapshot race; needs mutex design).
4. Subscription auto-update (highest benefit; fetch/parse currently have
   zero callers and unbounded body fetch - schema/merge semantics first).
5. Cross-process profiles locking (in-process store_mtx only today).
6. UI-25 bounded keyboard operability via app-level logical focus
   (no a11y tree without iced migration).
7. Carrier read batching (measure-first).
8. 64 KiB MAX_PAYLOAD (wire-breaking vs VM daemon; V2 negotiation only).
9. Upstream iced migration (enabler; verify vendored D21 fixes upstream).
S7 native REALITY: design/spike stage per section P.

R. Recommended next development milestone
-------------------------------------------
Execution 69: (a) engine log rotation + listener max_conns as a small
bounded reliability PR (highest benefit/effort), then (b) S7 design/spike
gate (clean-room MPL-2.0 provenance plan, threat model, interop test plan
against a stock Xray server, perf baseline) with a go/no-go decision before
any implementation authorization. Full ready-to-paste prompt:
04-roadmap/EXECUTION-68-PROMPT.md superseded by the E69 text in the backup
branch roadmap/EXECUTION-69-PROMPT.md (this report's companion file).

S. Remaining defects, limitations and deferred work
------------------------------------------------------
Deferred (explicit): R5 SOCKS flake mechanism (UNRESOLVED, diagnostics in).
Non-blocking residuals: down-pump send_data await not raced against
termination (pre-existing), carrier-blackout no-gap residual, Kind trust
boundary enforcement (protocol decision), unsigned artifacts, three
remaining test-strength items now covered except natural-wedge recurrence
monitoring via PR #19 apparatus if re-ported. No version change, no tag,
no release in E68.

T. Final checkpoint integrity
-------------------------------
Selections: initial bundle + final bundle (04-roadmap/recovery-final.bundle,
verify-okay) locally; root SHA256SUMS.csv sealed after this report (counts
in chat + 05-receipt.txt). Remote backup readback recorded in the receipt.

U. Complete ready-to-paste Execution 69 prompt
------------------------------------------------
See 04-roadmap/EXECUTION-69-PROMPT.md in this checkpoint and on
backup/execution-68 (roadmap/EXECUTION-69-PROMPT.md): bounded reliability
items (engine log rotation, listener max_conns) + S7 design/spike gate
with MPL-2.0 clean-room plan and go/no-go criteria; no implementation of
Native REALITY, no wire/deadline/version changes.
