# Smart Account — QEDGen impl-Kani verification

Nine properties (ten proofs), each fully generated from a `.qedspec` (State-driven symbolic
construction; only the effect / method call is agent-filled) and verified with
`cargo kani` against the real program. Uses the #182 Solana Kani abstraction
library (Pubkey Eq/Ord, PDA, logging/CPI stubs) auto-applied by the generator.

A **round-2 deep sweep** (below) adds three findings (1 HIGH, 2 MEDIUM), each
reproduced live against the running program with an anchor-ts harness. The HIGH
(hook-authority) also carries a generated guard-enforcement Kani harness
(`hook_authority_kani.rs`) that now CLOSES in Kani (~5s) as a machine-checked
**falsification** — it finds a valid policy whose hook constrains `HOOK_AUTHORITY`,
proving the guard is never enforced (drop-suppression cracks the earlier CBMC wall;
backlog R4 vs R2). The live drain repro carries the impact. These findings are in
addition to the ten green preservation proofs above.

| Property | qedspec | harness | proof(s) | result |
|---|---|---|---|---|
| **C** Settings well-formedness | `specs/settings/mirror.qedspec` | `src/kani_c_settings.rs` | `verify_set_time_lock_…`, `verify_change_threshold_…` | ✅ SUCCESSFUL |
| **A5b** Proposal vote-exclusivity | `specs/proposal/approve.qedspec` | `src/kani_proposal.rs` | `verify_approve_impl_ensures_0` | ✅ SUCCESSFUL (non-vacuous) |
| **A5a** No double approval (guard-enforcement) | `specs/proposal/dedup.qedspec` | `src/kani_proposal_dedup.rs` | `verify_approve_rejects`, `verify_approve_impl_ensures_0` | ✅ SUCCESSFUL |
| **A4** Approve threshold soundness | `specs/proposal/consensus.qedspec` | `src/kani_proposal_consensus.rs` | `verify_approve_impl_ensures_0` | ✅ SUCCESSFUL (non-vacuous) |
| **Reject** Reject cutoff soundness | `specs/proposal/consensus.qedspec` | `src/kani_proposal_consensus.rs` | `verify_reject_impl_ensures_0` | ✅ SUCCESSFUL |
| **Cancel** Cancel threshold soundness | `specs/proposal/consensus.qedspec` | `src/kani_proposal_consensus.rs` | `verify_cancel_impl_ensures_0` | ✅ SUCCESSFUL |
| **F** SpendingLimit decrement safety | `specs/policy/spending_limit_decrement.qedspec` | `src/state/policies/utils/kani_gen_spending.rs` (in-module) | `verify_decrement_impl_ensures_0` | ✅ SUCCESSFUL |
| **F-reset** SpendingLimit reset_if_needed panic-freedom | `specs/policy/spending_limit_reset.qedspec` | `src/state/policies/utils/kani_gen_reset.rs` (in-module) | `verify_reset_panic_free` | ✅ SUCCESSFUL (standard periods) |
| **C-gate** SpendingLimit allowlist soundness | `specs/policy/spending_limit_allowlist.qedspec` | `src/state/policies/implementations/kani_gen_allowlist.rs` (in-module) | `verify_validate_dest_impl_ensures_0` | ✅ SUCCESSFUL (non-vacuous) |

**Finding C (async execute skips the SpendingLimit destination allowlist).** The
allowlist gate `SpendingLimitPolicy::validate_payload` is pure over `(self,
payload)` — no `AccountInfo`/CPI — so it is Kani-tractable directly. This proof
machine-checks the gate is **sound**: it admits a destination only when the
allowlist is empty (open) or explicitly contains it. Finding C is that the ASYNC
execute path (`transaction_execute.rs` → `policy.execute` → `execute_payload`)
never invokes this gate, while the sync/create paths do — a missing-call-site
bug, not a bug in the gate logic. This green proof is the **regression guarantee
the fixed async path must satisfy** once the gate is wired onto it. (Findings A
and B are also missing-invocation bugs whose faithful harnesses need symbolic
`AccountInfo` + `invoke_signed` stubbing / Borsh round-trip modeling, not yet in
the Kani abstraction library — the live anchor-ts repros remain their evidence.)

A4/Reject/Cancel reconfirm Certora P-10 (`invariant_proposal_active/_rejected`)
over the REAL `Proposal::{approve,reject,cancel}`: a status flips to a terminal
vote state ONLY once its vote count reaches the threshold/cutoff. Each `requires`
pins the pre-state status to a non-terminal value (the methods never re-check
status before flipping, so an unconstrained already-flipped pre-state is a
spurious counterexample). These three exercise the `is .Variant` + `len(coll)`
DSL builtins.

## Round-2 deep sweep (live-repro evidence)

A second pass over the whole program (not just the policy module) surfaced three
more findings, all in the policy module and all reproduced live against the
running program (production code unchanged). Full mechanism / impact /
remediation: [`../audits/draft-advisory-policy-findings-round2.md`](../audits/draft-advisory-policy-findings-round2.md).

| # | Finding | Sev | Kani artifact | Live repro |
|---|---|:--:|---|---|
| **A** | Hook signs an arbitrary CPI as the global `HOOK_AUTHORITY` | **HIGH** | `specs/policy/hook_authority.qedspec` → `hook_authority_kani.rs` (`verify_validate_impl_ensures_0`, in-module) — guard-enforcement; ✅ CLOSES as a falsification (counterexample: `invariant()` accepts a `HOOK_AUTHORITY`-constraining hook) | `tests/suites/instructions/hookAuthorityDrain.ts` — drains a `HOOK_AUTHORITY`-owned token account, no owner signature |
| **B** | `SettingsChange` policy drops its mutation (no serialize-on-exit) | **MED** | — (remaining-account Borsh round-trip; not a pure-state property) | `tests/suites/instructions/settingsChangePolicy.ts` — success + rent spent, on-chain `Settings` unchanged |
| **C** | Async execute skips the SpendingLimit destination allowlist | **MED** | C-gate soundness proof above (`verify_validate_dest_impl_ensures_0`) ✅ green — the regression the fixed path must satisfy | `tests/suites/instructions/policyDestinationRecheck.ts` — lands at a removed destination; sync path rejects it |

**Hook-authority (A) — guard-enforcement harness.** `hook_authority_kani.rs`
encodes the property that `invariant()` should reject a `ProgramInteractionPolicy`
whose hook constrains an account to `HOOK_AUTHORITY_PUBKEY` — it doesn't (the
`ProgramInteractionHookAuthorityCannotBePartOfHookAccounts` guard is defined but
referenced nowhere). The harness is fully generated from `hook_authority.qedspec`
(state-struct construction). It navigates a nested `Option<Hook{ Vec<AccountConstraint{
Vec<Pubkey> }> }>` container, which earlier OOM'd CBMC (20,322 VCCs) — the blowup was
the symbolic state's `Vec` *destructor*, not the property. Drop-suppression
(`ManuallyDrop` the state + by-reference reads; backlog R4) removes that teardown,
cutting it to 528 VCCs so Kani **closes in ~5s and returns a counterexample**: a
valid `ProgramInteractionPolicy` whose hook constrains `HOOK_AUTHORITY`. So the
guard-enforcement property is now **machine-checked FALSE** (per the falsify
discipline, `FAILED`-with-counterexample is the success signal); it flips to `PASS`
once the guard is wired — the regression gate. The live drain repro carries the impact.

## Run

    cd ../../smart-account-program/programs/squads_smart_account_program
    cargo kani --harness verify_set_time_lock_as_authority_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness verify_change_threshold_as_authority_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness verify_approve_impl_ensures_0 --features no-entrypoint -Z stubbing
    # A4/Reject/Cancel — module-qualified (the A4 `approve` leaf name is shared
    # with A5b's, in a different module):
    cargo kani --harness kani_proposal_consensus::verify_approve_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness kani_proposal_consensus::verify_reject_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness kani_proposal_consensus::verify_cancel_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness verify_decrement_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness verify_validate_dest_impl_ensures_0 --features no-entrypoint -Z stubbing
    # A5a — guard-enforcement (reject) + ensures, module-qualified:
    cargo kani --harness kani_proposal_dedup::verify_approve_rejects --features no-entrypoint -Z stubbing
    cargo kani --harness kani_proposal_dedup::verify_approve_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness verify_reset_panic_free --features no-entrypoint -Z stubbing
    # E-A hook-authority — guard-enforcement FALSIFICATION (module-qualified).
    # Closes in ~5s and returns a counterexample (VERIFICATION: FAILED IS the
    # success signal — the guard-enforcement property is proven FALSE):
    cargo kani --harness hook_authority_kani::verify_validate_impl_ensures_0 --features no-entrypoint -Z stubbing

**Live reproducers (round-2 findings).** All three anchor-ts suites are green on
the reviewed commit `80bf1f7` with production code unchanged — they drive the real
instructions via the SDK and assert the vulnerable behavior:

    solana-test-validator --reset --quiet \
      --bpf-program noopb9bkMVfRPU8AsbpTUg8AQkHtKwMYZiFUjNRtMmV tests/fixtures/noop.so &
    solana program deploy target/deploy/squads_smart_account_program.so --program-id test-program-keypair.json
    cp test-program-keypair.json target/deploy/squads_smart_account_program-keypair.json
    ( cd sdk/smart-account && npx tsc )
    npx mocha --node-option require=ts-node/register --extension ts -t 1000000 tests/repro_index.ts

**F-reset (`reset_if_needed` panic-freedom).** The method does
`checked_sub/div/mul/add(…).unwrap()` on period arithmetic; the harness
(`pragma kani_panic_free`) calls it and lets Kani's built-in unwrap/overflow/
division checks verify it can't abort. Scoped to the **standard** periods
(OneTime/Daily/Weekly/Monthly), under the emergent precondition
`0 <= usage.last_reset <= current_timestamp` — a real on-chain invariant
(`last_reset` is a timestamp initialized to `start ≥ 0` and only ever advanced to
`≤ now`) that must be assumed explicitly because `invariant()` itself `.unwrap()`s
`expiration` and so panics on fully-symbolic input. **Remaining tail:**
`PeriodV2::Custom(i64)` — its panic-freedom (a `checked_div` by zero iff
`Custom(0)`) depends on the `Custom period > 0` invariant clause, which needs a
non-panicking way to assume it (a tuple-variant `is .Custom` guard); tracked
separately.

## Regenerate a harness scaffold from its spec

    qedgen codegen --spec <spec>.qedspec --kani-impl --kani-impl-brownfield \
        --target anchor --kani-impl-output <out>.rs
    # then re-apply the AGENT-FILL (2/2) effect (see the committed harness for the fill)

The AGENT-FILL (2/2) site = the real state mutation + validity gate (e.g.
`state.time_lock = new; state.stale_transaction_index = state.transaction_index;
state.invariant().is_ok()`) or the real method call (`state.approve(signer, …)`,
`state.decrement(amount)`). Everything else — construction, snapshots, requires/
ensures, stubs, unwind — is generated.
