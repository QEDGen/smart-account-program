# FV Scoping — Squads Smart Account Program v0.1

**Program:** `squads_smart_account_program` (Anchor, ~13k LOC)
**Reviewed commit:** `80bf1f7ad28fd1176c364879776982730b8e9c80` (mainnet, 2026-01-27)
**Prior audits:** OtterSec, Certora (Certora also FV'd the consensus core)
**Intent:** **Falsify against the vulnerable commit.** Each property below encodes the
*correct* invariant. Against `80bf1f7`, QEDGen's Kani/proptest passes should yield a
counterexample for the [falsify] rows and the Lean proof should fail at the cited site.
These specs double as regression gates once fixes land.

---

## Trust boundary

**Verify (in scope):** authorization (signer + permission gates), the proposal state
machine, `Settings` well-formedness, per-period spend conservation, cross-handler guard
consistency, arithmetic safety in the policy accounting.

**Trust (axiomatized):** SPL Token / Token-2022 CPI semantics, Solana runtime (PDA
derivation, ownership, rent), Anchor account (de)serialization *except* where a finding is
precisely that serialization was skipped (E-B), Clock monotonicity.

**Consensus model.** Two `ConsensusAccount` variants — `Settings` (m-of-n multisig) and
`Policy` (programmable spend rule). Both implement the `Consensus` trait
(`interface/consensus_trait.rs`). Proposals: `Draft → Active → {Approved,Rejected,Cancelled}
→ Executed`, gated by threshold vote + time-lock. All findings in our corpus are in the
**policy layer** (post-dates the prior audit of the core).

---

## Property catalog

Legend — **P**=preserve (proves correctness), **F**=falsify (reproduces a known finding).
Backend fit: L=Lean proof, K=Kani BMC, PT=proptest. `state_repr`: flat = default
`structure State`; adt = `pragma state_repr = adt`.

### A. Consensus / authorization — the multisig core  [preserve]

| # | Property | Code | Backend | Notes |
|---|----------|------|---------|-------|
| A1 | Execute requires `proposal.status = Approved`; any other status rejects | `transaction_execute.rs:83-92` | L, K | branch guard |
| A2 | Executor is a member **and** holds `Execute` permission | `transaction_execute.rs:73-80` | L, K | |
| A3 | Time-lock: `now - approved_ts >= time_lock` | `transaction_execute.rs:85-89` | L, K | needs symbolic Clock |
| A4 | `status = Approved` ⟺ `approved.len() >= threshold` | `proposal.rs:52-72` | L, K | threshold soundness |
| A5 | Voter holds `Vote`; approve/reject idempotent-guarded; no member in both `approved` & `rejected` | `proposal_vote.rs:57-64`, `proposal.rs:54-62,77-85` | L, K | approve removes prior reject vote and vice-versa |
| A6 | Cannot approve/reject a stale proposal: `transaction_index > stale_transaction_index` | `proposal_vote.rs:74-77` | L, K | **note asymmetry:** stale-but-`Approved` is still *executable* (`transaction_execute.rs:93-95`) — design choice, exploited by E-C |

### B. Proposal state machine  [preserve]

| # | Property | Code | Backend | Notes |
|---|----------|------|---------|-------|
| B1 | Only legal transitions; terminal states (`Executed/Rejected/Cancelled`) never leave | `proposal.rs` + vote/execute handlers | L | **adt** state_repr — the canonical inductive example |
| B2 | One-shot execution: `Executed` cannot re-execute | `transaction_execute.rs:217` + A1 gate | L, K | reentrancy / double-spend guard |

### C. Settings well-formedness  [preserve]  ← **spec first**

The program already hand-writes this as `Settings::invariant()` and calls it "at the end of
every instruction that modifies Settings" (`settings.rs:189-247`). Formalize as a single
`property ... preserved_by all` over every settings mutator (`add_signer`, `remove_signer`,
`change_threshold`, `set_time_lock`, and the `SettingsChange` policy path). Ten conjuncts:

- no duplicate signers; `signers.len() <= u16::MAX`; every `permissions.mask < 8`
- `num_proposers > 0`, `num_executors > 0`, `num_voters > 0`
- `0 < threshold <= num_voters`  ← **anti-brick / anti-lockout**
- `stale_transaction_index <= transaction_index`
- `time_lock <= MAX_TIME_LOCK` (3 months, `settings.rs:19`)

**Backend:** L, K. Highest-leverage: a `remove_signer` dropping the last voter, or a
threshold above the voter count, bricks the wallet. Spec proves *every* mutator preserves it.

### D. Spending-limit conservation  [falsify]  ← existing `.qedspec`

**Invariant:** total per-period outflow (direct spends **+** delegation increases) `<= limit`,
i.e. `remaining <= limit` with *both* paths debiting `remaining`.

**Violation:** the delegate guard is inverted — `require_gte!(post_delegate.1,
tracked_delegate.1)` (`account_tracking.rs:180`) asserts `post >= pre`, permitting untracked
*growth* of `delegated_amount` (comment claims "may decrease"). A delegate extracts that delta
later, outside the spending-limit accounting. Existing spec:
`formal_verification/specs/policy/spending_limit_conservation.qedspec` (`increase_delegation` debits `remaining`; the
impl does not). Cross-ref the self-check `remaining_in_period <= max_amount`
(`spending_limit_v2.rs:209-241`).

**Backend:** L (fails at guard), K/PT (yields the exploit trace). state_repr: flat.

### E. Round-2 advisory findings  (`audits/draft-advisory-policy-findings-round2.md`)

| Finding | Property | Code | Fit | Plan |
|---------|----------|------|-----|------|
| **E-A** hook signs arbitrary CPI as global `HOOK_AUTHORITY` | program never `invoke_signed`s as `HOOK_AUTHORITY` for a policy-controlled ix; unused guard `ProgramInteractionHookAuthorityCannotBePartOfHookAccounts` must fire | `program_interaction.rs:408-481`, `errors.rs:176` | **poor for L** — CPI-privilege, not a state invariant | Kani harness over account-meta construction + guard-presence lint. Not a Lean proof. |
| **E-B** `SettingsChange` policy doesn't persist | `AddSigner ⇒ signer ∈ settings.signers` in the post-state | `settings_change.rs:279-332` (no `try_serialize`/`exit`) | **good** — success-but-no-effect divergence | flat state_repr; spec the effect, impl drops it |
| **E-C** async execute skips destination allowlist | `destination ∈ allowed_destinations` on **both** sync and async execute paths | `transaction_execute.rs:198` + spending-limit policy | **good** — cross-handler guard drift | `preserved_by all` across both execute handlers |

### F. Arithmetic safety  [preserve]

`spending_limit_v2.rs` mixes `checked_*` (`reset_if_needed` :136-174, `checked_sub().unwrap()`)
and `saturating_*` (balance deltas, `saturating_mul(periods_passed)` on the accumulate path).
Spec: reset/decrement never panics and never over-credits `remaining`. **Backend:** K, PT.

---

## Sequencing

1. **C — Settings well-formedness.** Already a written invariant; cleanest win; guards the whole multisig.
2. **A + B — consensus authorization + proposal state machine.** The reason a multisig exists (adt state for B).
3. **D — spending-limit conservation.** Extend existing spec; delivers the delegation counterexample.
4. **E-B, E-C.** The two policy divergences that fit the declarative model.

**Deferred / non-fit:** E-A (hook authority) → Kani + lint, not spec-and-prove. F → fold into
D's harness rather than a standalone spec.

## Open items
- Re-run `qedgen spec` — the stale `.qed/last-error` (`missing field metadata`) predates this scoping and likely reflects an old IDL/spec input.
- Confirm symbolic-Clock support for A3/A6 time-lock reasoning (Anchor `--kani-impl`).

---

## Appendix — cross-check vs Certora FV report

Source: `audits/certora_smart_account_audit+FV.pdf` (FV section pp.16–31, rules P-01…P-11;
manual audit pp.5–15). Prover: SBFv1, solana-cli 1.18.16, loops unrolled ≤3, `Vec` →
static `NoResizableVec`, `Clock::get()` = arbitrary strictly-monotonic, sync tx = exactly 2 signers.

**Headline:** my consensus-core classes (A/B/C) are **strongly in line with** — in fact already
formally verified by — Certora P-01…P-11. My policy-layer classes (D/E/F) are **entirely
outside** Certora's scope: excluded by explicit FV assumption *and* untouched by the manual
audit (0 policy findings; manual audit = 1 Med / 1 Low / 5 Info, all in the core).

### Where I overlap with Certora (core — they already proved it)

| My # | Certora rule(s) | Relationship |
|------|-----------------|--------------|
| A1 (execute needs Approved) | P-10 `invariant_proposal_approved`, `invariant_settings_proposal_approved` | covered |
| A3 (time-lock) | P-10 "time between Approved and execution ≥ time_lock" | covered |
| A4 (Approved ⟺ approvals ≥ threshold) | P-10 `invariant_proposal_active` (→Approved ⇒ approved.len == threshold) | covered |
| A6 (no approve/reject when stale) | P-10 "→Approved/Rejected ⇒ not stale"; `proposal_stales_if_settings_changes` | covered |
| B1 (state machine) | P-10 full automaton — all `invariant_proposal_*` + liveness (`*_eventually_*`) | covered, **more thoroughly** (temporal/liveness, which QEDGen does not do) |
| B2 (one-shot execution) | P-10 `invariant_proposal_executed` (final state) | covered |
| C (Settings::invariant preserved_by all) | **P-06** (`settings_invariant_*` across every mutator) + P-04 (sync path) | **direct match** |
| A2/A5 (executor/voter permission, no double-vote) | P-01 sync integrity + P-02 sync no-double-approve (**sync-only, 2 signers**); async via P-10 automaton | **partial** — async per-signer `Execute`/`Vote` permission is not a named async rule |

Certora-only extras (no analogue in my catalog, worth noting): P-03 sync⇔async equivalence,
P-05 allocator soundness, P-07 invalidate-prior-transactions, P-08/P-09 controlled vs
non-controlled authority, P-11 proposal has enough allocated space.

**Takeaway on A/B/C:** these are validated invariant choices, but they are *not* falsification
targets — Certora proved them green, so QEDGen would re-derive (prove), not break them. Value
here is complementary, not novel: unbounded proofs vs Certora's ≤3-loop / 2-signer / static-Vec
bounds. Keep C as the warm-up (it re-derives a known-true invariant end-to-end) but do not
oversell it as a finding.

### Where Certora has NO coverage (the entire differentiated surface)

Explicit FV exclusions (report p.17): *"We do not consider CPIs as well as PDA computations"*
(l.553); *"no serialization/deserialization code has been taken into account… accounts initially
filled with arbitrary values"* (l.548–551); *"code that performs account reallocation or rent
computations"* (l.554); `SettingsAction::AddSpendingLimit` / `RemoveSpendingLimit` *"ignored by
verification"* (l.572). Grep of the whole PDF for `policy|hook|delegat|spending_limit_v2|
account_tracking|remaining_in_period` → **0 hits** (only `settings_change_threshold`, a core action).

| My # | Certora | Why it's a genuine gap (not a contradiction) |
|------|---------|----------------------------------------------|
| **D** spending-limit conservation / delegation | none | policy accounting never modeled; delegation guard never seen |
| **E-A** hook CPI authority | none | **CPIs explicitly excluded** (l.553) |
| **E-B** SettingsChange doesn't persist | none | **serialization excluded** (l.548–551) → the prover auto-persists the in-memory mutation, so a *missing `try_serialize`* is invisible to it. This is why Certora's **P-06 "Verified"** and our E-B bug **coexist without contradiction** — P-06 checks the in-memory struct, the bug is that it isn't written back. |
| **E-C** async allowlist bypass | none | policy `execute` path not modeled; async execute abstracted |
| **F** arithmetic in `spending_limit_v2` | none | policy module out of scope |

### Consequence for sequencing

The plan still holds, but reframe priorities by **novelty**:
- **C** = reconfirmation (matches P-06). Good as a warm-up / methodology check; **not** a finding.
- **A/B** = reconfirmation (match P-01/02/10). Only novel angle = unbounded (Certora bounds loops ≤3, sync to 2 signers). Optional.
- **D, E-B, E-C, E-A, F** = **the real value** — every one sits in Certora's explicit blind spot.
  Move D and the E-family ahead of A/B for impact; keep C first only as a plumbing warm-up.
