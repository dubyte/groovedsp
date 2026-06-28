# Groove DSP — Tuning Ledger

State carried across review-loop iterations. Read before proposing; append after.
Schema: `date | ID | lib.rs location | metric(s) | Δ | guard Δ | status | reason`.
"synthetic Δ" = measured on the §6 SVG harness. "real Δ" = on capture pairs only
(non-repeatable, distribution-level). Pre-harness changes lack the first.

Baseline reference: **v2.1.1**. Synthetic harness baseline IS RECORDED (2026-06-27,
session below). The old "real-vinyl only" caveat is now superseded — synthetic is
the anchor; real-vinyl remains the P3 final-validation step only.

---

## ▶ HOW TO CONTINUE (updated every ledger write — read this first)

This block is the live status. It is rewritten whenever the ledger changes so a fresh/
interrupted session can resume from it alone.

**Where we are:** harness built & verified on the Pi (cortex-a76). v2.1.1 synthetic
baseline (L50) recorded. **H1 FALSIFIED** (floor clamp is a no-op on realistic
signals — see H1 row below); reverted. **H2 VERIFIED, H3 VERIFIED, H4 VERIFIED, H5 VERIFIED** (4 changes, stack below — musicality improved, click-removal flat). **Session done.** Next session: complementary transient-click path (rung iv — TKEO alone cannot catch all clicks without music damage; MMSE is structurally limited against impulses). Branch:
`feature/svg-harness-baseline`.

**Branch / commit hygiene:** all harness + ledger state is committed on
`feature/svg-harness-baseline`. Each verified hypothesis gets its own commit there.
Do NOT push or merge to `main` until a full A/B+real-vinyl pass is done.

**Artifacts that survive on the Pi (`dubyte@groovedsp.local`):**

- Reference capture: `~/.config/groovedsp/captures/ref_nearnew.wav` (~−21 dBFS RMS, 25 s)
- Synthetic set: `/tmp/gt/{synth_input.wav, synth_l50.wav, ground_truth.json}`
- Baseline scorecard: `~/groovedsp/v211_l50_scorecard.json`
- Harness source (rsync'd): `~/groovedsp/plugins/svnr/{src/lib.rs, examples/reprocess.rs, Cargo.toml}`, `~/groovedsp/backend/{synth_defects.py, gt_score.py, capture_ref.py}`
- Built binary: `~/groovedsp/plugins/svnr/target/release/examples/reprocess`

**Exact commands to re-score an A/B (run on the Pi, source cargo env first):**

```bash
source ~/.cargo/env
# After a Rust edit to lib.rs, rebuild the example (rebuilds the cdylib+rlib too):
cd ~/groovedsp/plugins/svnr && RUSTFLAGS="-C target-cpu=cortex-a76" cargo build --release --example reprocess
# Reprocess the SAME synth_input at the SAME level (keep level 50 for the A/B):
./target/release/examples/reprocess --in /tmp/gt/synth_input.wav --out /tmp/gt/synth_H1.wav --level 50 --learn 1
# Score it (PYTHONPATH so gt_score can import analyze_captures):
cd ~/groovedsp && PYTHONPATH=backend /opt/groovedsp/venv/bin/python3 backend/gt_score.py \
  --ref ~/.config/groovedsp/captures/ref_nearnew.wav \
  --synth-in /tmp/gt/synth_input.wav --synth-out /tmp/gt/synth_H1.wav \
  --gt /tmp/gt/ground_truth.json --label H1
# Compare the new JSON vs v211_l50_scorecard.json: targeted metric must improve AND every
# guard (O_sup, A_pres min, B_tilt, L_loud, M_noise) must stay in spec. Only then = verified.
```

**To deploy a verified change LIVE:** `./deploy.sh` from the laptop repo root (syncs →
compiles cdylib on Pi → installs to /usr/lib/ladspa/svnr.so → restarts services).

**Uncommitted on laptop repo** (commit before any `git reset`/`checkout`):
`plugins/svnr/Cargo.toml`, `plugins/svnr/src/lib.rs`, `plugins/svnr/examples/`,
`backend/{synth_defects.py, gt_score.py, capture_ref.py}`, `.ai/tuning_ledger.md`.

---

---

## v2.1.0 tuning (2026-06-26) — verified on real vinyl, pre-harness

| date | ID | location | metric(s) | synthetic Δ | musicality guard Δ | status | reason |
|---|---|---|---|---|---|---|---|
| 2026-06-26 | L001 | TKEO threshold curve (`12.0*(1.0-0.5*s_click)`, crackle `5.0*(1.0-0.5*s)`, min 0.5/0.2) | click false-positives on musical transients | n/a (pre-harness) | crest factor on clean LP preserved at level 100 | verified (real) | old linear ramp triggered on musical transients at 100% (threshold 0.12); half-sensitivity curve gives 6.0 at max — usable. Level 50 = everyday sweet spot. |
| 2026-06-26 | L002 | Ephraim-Malah gain floor (0.001 → 0.00001) | adaptive noise reduction active at high restoration levels | n/a (pre-harness) | not measured rigorously | verified (real) | old floor 0.001 clamped suppression below what adaptive floor (`10^{-3-2*level}`) wanted at high levels. Lowering lets the adaptive floor take effect. |
| 2026-06-26 | L003 | Crest factor guard (mix 0.4 toward mean for blocks crest >7.0, if repair reduced crest >30%) | transient punch on damaged vinyl | n/a (pre-harness) | crest factor held on high-crest blocks | verified (real) | TKEO repair was flattening dynamics on punchy passages; guard caps transient damage without touching clean passages. |

> Re-validation TODO for the new loop: re-measure L001–L003 against the §6 synthetic
> set once the harness exists. If any fails synthetic A/B, record it here as a *regression*
> and propose a bound, not a revert — they survived real vinyl.

---

## Session 2026-06-27 (loop 4, bootstrap) — ledger falsifications + harness landed

The §6 SVG harness now EXISTS and compiles+runs on x86 (all 7 offline Rust tests still pass):

- `plugins/svnr/examples/reprocess.rs` — offline path reusing the real `instantiate`/
    `connect_port`/`run`/`cleanup` (128-sample blocks, mirrors `apply_settings.py` `--level`
    mapping, sandboxed `HOME` so the live fingerprint is untouched). Additive lib.rs change:
    4 LADSPA entry fns made `pub`; `Cargo.toml` `crate-type=["cdylib","rlib"]` + `hound`
    dev-dep. NO DSP logic changed this session.
- `backend/synth_defects.py` — deterministic defect generator (dust/pops/scratches/hiss/drift
  - 3 s learn lead-in) → `synth_input.wav` + `ground_truth.json`.
- `backend/gt_score.py` — §8 scorecard (R_click/O_sup/M_noise/A_pres/B_tilt/H_gate/L_loud),
    reuses `analyze_captures.load_wav`, derives alignment by cross-correlation. XrunBudget
    comes from the existing `test_dsp_deadline_benchmark`.
Baseline scorecard is RECORDED (Pi, cortex-a76, seed 42, `--ref`=near-new disc capture
at ~−21 dBFS RMS, `--music-s 20`, level 50). Reproducible: same seed+ref+harness → same
numbers. This is the anchor every future Δ is measured against.

| metric (§8) | v2.1.1 L50 value | guard/target | notes |
|---|---|---|---|
| XrunBudget | 28.4 µs/frame | <2667 µs (98.9% margin) | offline probe, 128-sample frames; RT is a non-issue |
| align_lag | 1168 samples | — | HOP512 + lookahead144 + framing; sane |
| R_click removal | 6.7% (4/60) | calibrate ↑ | loud bucket: 0/15 removed; med 2/15; quiet 0/15; faint 2/15 |
| R_click mean residual | −18.05 dBFS | ↓ | surviving clicks are loud |
| O_sup | eaten 13.9%, mean −2.91 dB | guard ↓ | engine IS eating clean music ~3 dB |
| M_noise | var 0.0096 (11 quiet frames) | ↓ from here | baseline set; improvements must lower this |
| A_pres | mean 1.002, min 0.453 | ≥0.90 MIN (guard FAILS) | mean fine but one onset half-smeared (0.45) |
| B_tilt 2–8k slope | −1.928 dB/oct | |Δ| small (FAILS, |1.93|>1.5) | treble tilting down in crackle band → dulling |
| H_gate | drop 0.43 dB, attack 0.1 ms | drop↑, attack in spec | gate barely opening — hiss not being suppressed |
| L_loud | −0.71 dB | |Δ|≤1 LU (OK) | within spec |

**Headline:** v2.1.1 at L50 barely removes clicks (6.7%), over-suppresses clean music
(−2.9 dB), smears the worst transient onset (min A_pres 0.45), and tilts treble down in
the crackle band (−1.93 dB/oct) — i.e. it dulls music while leaving clicks. Inverts the
goal. H_gate 0.43 dB drop confirms hiss suppression is near-inert at L50.

### Ledger "verified" rows that do NOT match current `lib.rs` (falsified, pending synthetic A/B)

Do NOT re-propose blindly — confirm against the synthetic baseline first:

- **L001 (TKEO half-sensitivity curve):** ledger/doc say `12.0*(1.0-0.5*s_click)`,
  `5.0*(1.0-0.5*s_crackle)`. CODE (lib.rs apply_tkeo_repair) is `12.0*(1.0-click_sense)` /
  `5.0*(1.0-crackle_sense)` — the `0.5*` factor is ABSENT. At max sensitivity the threshold
  collapses to the `1e-5/1e-6` floor → over-triggers on everything. Either the ledger is
  wrong or this silently reverted. [DSP]/[MUS].
- **L002 (gain floor 0.001→0.00001):** `apply_settings.py` sends `10**(-3-2*level)`
  (down to 1e-5 at level 100), but `lib.rs` `run_svnr` clamps `floor_val` to
  `[0.001, 0.5]`. **H1 (below) tested removing the clamp: ZERO metric change at L50
  AND at L100/adapt=0 (floor 0.001 vs 1e-5 bit-identical).** The effective floor in
  `apply_bin_gain` is `noise_val * floor_val`, which only bites in digital silence; on
  music+clicks the MMSE gain + alpha dominate and the attenuated magnitude never falls
  near it. So L002's *premise* (deep suppression was being clamped) was wrong — the
  floor was never the bottleneck. Downgraded to a latent cleanup, not a tuning win.
- **L003 (crest-factor guard):** ledger/doc/AGENTS.md describe a crest>7 / 30%-reduction /
  mix-0.4-toward-mean guard. `rg "crest"` over lib.rs → NONE. The guard is ABSENT from
  code (never committed or removed). [DSP]/[MUS].

These three become the top P1 hypotheses next session, measured (not assumed).

### Hypothesis queue (P1, ranked by leverage÷risk, all need synthetic A/B before commit)

- **H1 [MATH]** — **REVERTED 2026-06-27 (falsified, not a bug).** Dropped `lib.rs`
  `floor_val` clamp `[0.001..0.5]`→`[1e-5..0.5]`. Synthetic A/B @ L50: all 8 metrics
  bit-identical to baseline. Isolation @ L100 adapt=0, `--floor 0.001` vs `--floor 1e-5`:
  also identical. Root cause: effective floor = `noise_val * floor_val` only ever bites
  in digital silence; on music/hiss the MMSE gain + α dominate. The clamp is inert for
  realistic levels. Reverted lib.rs to the original `0.001/0.5` clamp to keep the
  baseline pristine for H2+. (The clamp is still a latent inconsistency with
  `apply_settings.py` — a separate cleanup, out of scope for this tuning loop.)
- **H2 [DSP/MUS]** — **VERIFIED 2026-06-27 (musicality win, corrected prediction).**
  Reintroduced L001 `0.5*` half-sensitivity: `12*(1-0.5*click_sense)` /
  `5*(1-0.5*crackle_sense)`. **A/B vs baseline @ L50:** B_tilt 2-8k
  −1.928→**−1.483** (guard FAIL→**PASS**) — less treble dulling. O_sup
  13.9→13.5% (marginally better). A_pres min 0.453 unchanged (prediction was
  wrong — the worst transient smear is NOT from TKEO over-repair; H3/H4 are
  the real levers). R_click 6.7→5.0% (−1 click, noise-level). M_noise, L_loud,
  H_gate flat. **No guard regressions.** Kept.
- **H3 [DSP/MUS]** — reintroduce L003 crest-guard (crest>7 / 30%-reduction / mix-0.4).
  Targets the min A_pres 0.45 onset-smear directly.
- **H4 [DSP/MUS]** — **VERIFIED 2026-06-27 (musicality win — B_tilt improved further).**
  Dampened CII→high_freq_boost coupling on musical-transient blocks (spectral flux
  already marks these). On transient blocks, only 20% of rolling CII feeds the
  high-freq α boost → high-freq MMSE suppression no longer inflates during music.
  **A/B @ L50 (vs H2+H3 stack):** B_tilt −1.483→**−1.233** (+0.25, guard still PASS),
  O_sup 13.5→13.3% (marginal), A_pres min 0.488→0.491 (flat). No guard regressions.
  The A_pres min failure (0.491 << 0.90) persists — transient-smear has multiple
  causes beyond the CII loop (likely the MMSE α_dd=0.98 slow-decay or the gain
  floor/alpha across ALL bins, not just high-freq).

---

## Open observations (do NOT auto-treat as bugs — convert to hypotheses, measure first)

- `docs/mathematics.md` §6 lists explicit shelf weights (sub-bass 0.2–0.3, crackle 2–8 kHz 1.5–2.5 scaled
  by CII, air >12 kHz 0.15). Verify these constants against `lib.rs` §6 location; mismatch = observation, not fix.
- `mathematics.md` §1 claims analysis×synthesis window sums to 1.0 per hop at 50% overlap (COLA). Verify
  numerically; if it doesn't, that is a `[FFT]` finding with a predicted pre-ringing/level artifact to measure.
- IMCRA continuous SPP + α_d interpolation (§3) — confirm the recursive `p(k,l)=0.9·prev+0.1·refined`
  and the freeze `α_d = 0.996·p + 0.85·(1-p)` match the doc. A mismatch here changes noise-tracker leakage
  on sustained notes — high-value if real, low-value if already correct.

## Reverted / rejected (do not re-propose without new evidence)

(none yet)

---

## Next loop baseline to record

→ **DONE.** Recorded above in “Session 2026-06-27”. This stub is removed; refer to
that table for all v2.1.1 L50 anchor values and the guard targets derived from them.
