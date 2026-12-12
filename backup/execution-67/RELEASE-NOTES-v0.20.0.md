# MultiTunnel v0.20.0 (DRAFT - not published; RELEASE_AUTHORIZATION remains NO in E63)

## Summary
Foundation Phase integration: adapter/service UI foundation (S29, visually accepted) plus the
S26 transport-reliability remediation series, closing with sender-owned transmission completion
and cancellation-safe AsyncWrite. No wire-protocol changes; no configuration migration required.

## User-visible changes
- Foundation UI: adapter controls, settings/log exports, empty/loading/error states, hierarchy and
  keyboard-safety improvements in the desktop app (S29; Escape-only keyboard support remains).
- Transport reliability (invisible but material):
  - Clean end-of-stream now requires confirmed transmission: a truncated transfer ends in an
    error instead of a misleading clean EOF (cumulative-ACK frontier + sealed boundary, D37).
  - Replay-owned frames can no longer be mistaken for delivered data during close.
  - Grace-expiry truncation terminates with CLOSE(Error); truncated forward streams abort the
    target connection instead of presenting a clean FIN after a partial request.
  - Half-close expiry now surfaces a terminal error to the local application instead of hanging.
  - BondStream writes are cancellation-safe: cancelling a pending write commits nothing and
    never misreports byte counts (D38).
  - Half-close sleep removal retained (writes are awaited before FIN; ordering preserved).

## Known limitations (non-blocking, tracked)
- A fully blacked-out bond with a caught-up peer can still hit the documented D32 no-gap
  residual (peer read waits until its own timeout/application gives up).
- Worst-case teardown on a dead bond is bounded by grace + CLOSE windows (~60 s).
- Artifacts are unsigned (no signing step in release.yml).
- Historical one-test CI deadline wedges (runner-load class) remain documented; the systematic
  30 s close burn they were conflated with is fixed.
- Frame-Kind trust boundary unchanged (bond layer assumes authenticated carriers).

## Platforms / artifacts (from release.yml, unchanged)
- Windows x64: multitunnel-v0.20.0-windows-x64.zip (multitunnel.exe, multitunnel-tray.exe,
  config.example.json, LICENSE, THIRD_PARTY_NOTICES.md, server scripts, README, QUICKSTART).
- Linux daemon: mt-merge-server-x86_64-unknown-linux-gnu, mt-merge-server-aarch64-unknown-linux-gnu.

## Upgrade considerations
- No config format change in this train; existing config.json remains valid.
- Server side: redeploy mt-merge-server to the matching version (scripts download by tag).

## Version-update plan (NOT executed in E63 - separate authorization required)
Per established convention (PROJECT_MEMORY v0.19.1 record): bump
[workspace.package].version 0.19.1 -> 0.20.0 in Cargo.toml BEFORE tagging, plus the two
Cargo.lock workspace entries (mt-app, multitunnel); verify compiled identity
(`multitunnel --version` -> 0.20.0, banner, mt-app embedded string, zero 0.19.1 strings in
verify-scope surfaces, GUI smoke), then tag v0.20.0 on the verified main commit.
Historical PROJECT_MEMORY records mentioning 0.19.1 are history and must not be rewritten.

## Checksums
Post-release: compute SHA256 of the three published assets from the release API/download and
record them in the release checkpoint (workflow does not publish checksums).

## Proposed commands (for the future authorized release execution; do not run in E63)
1. Bump version on main via PR (0.19.1 -> 0.20.0, Cargo.toml + Cargo.lock entries only).
2. Observe main CI green.
3. `git tag -a v0.20.0 -m "MultiTunnel v0.20.0" <main-sha> && git push origin v0.20.0`
4. Observe release.yml run; verify assets; record checksums; hand-patch release notes if needed.
Rollback: delete the tag/release before dissemination; never move an existing published tag.

## E64 addendum (2026-12-12)
- Candidate-tree validation rerun in E63 on tree 9496c0e0...: fmt/clippy clean,
  workspace 621/0, release build OK, `multitunnel --version` -> 0.19.1 (pre-bump),
  GUI smoke ok. Post-bump validation (0.20.0 identity) remains to be run in the
  integration execution.
- Checksum commands (run after release assets exist; never before):
  `gh release download v0.20.0 --dir assets` then
  `Get-FileHash assets/* -Algorithm SHA256` / `sha256sum assets/*`;
  record digests in the release checkpoint and cross-check the release API digests.
- Signing disposition: UNSIGNED (no signing step in release.yml). Do not describe
  artifacts as signed. SmartScreen warnings on unsigned Windows binaries are expected.
- Governance blocker at E64: PR #20 needs 1 approving review (0 present); merge
  and therefore tagging remain pending owner-secured approval. This draft does not
  change that; no tag was created.

## E66 finalization (2026-12-12)
- Governance reconciled (owner-authorized permanent solo-maintainer policy):
  required approving reviews 1 -> 0, admins enforced; all other protections retained.
- PR #20 merged as 003c9e4f47594687afeab51d7a0d07732cfa0d03 (tree 9496c0e0... verified).
- Release preparation merged via PR #21 as a95ff83417385710d7a99255298da6a1fe336804
  (tree 9a610897f8028bd04eb3b9d0085d20b1db55c860 == versioned candidate tree).
- Proposed tag target: a95ff83417385710d7a99255298da6a1fe336804 (main, version 0.20.0).
- Native validation on e516e56: workspace 621/0, clippy/fmt clean, release build OK,
  compiled identity MultiTunnel 0.20.0 (zero 0.19.1 strings), GUI smoke ok.
- Hosted: PR #21 run 48933720058 4/4; post-merge main run 48934139542 4/4.
- Checksums: after assets exist, download and SHA256 them (workflow publishes none).
- Signing: UNSIGNED. Tag/publish still require separate RELEASE_AUTHORIZATION=YES (E67).
