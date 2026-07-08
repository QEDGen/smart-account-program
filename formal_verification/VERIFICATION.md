# Smart Account — QEDGen impl-Kani verification

Three properties, each fully generated from a `.qedspec` (State-driven symbolic
construction; only the effect / method call is agent-filled) and verified with
`cargo kani` against the real program. Uses the #182 Solana Kani abstraction
library (Pubkey Eq/Ord, PDA, logging/CPI stubs) auto-applied by the generator.

| Property | qedspec | harness | proof(s) | result |
|---|---|---|---|---|
| **C** Settings well-formedness | `smart_account_settings_mirror.qedspec` | `src/kani_c_settings.rs` | `verify_set_time_lock_…`, `verify_change_threshold_…` | ✅ SUCCESSFUL |
| **A5b** Proposal vote-exclusivity | `smart_account_proposal_approve.qedspec` | `src/kani_proposal.rs` | `verify_approve_impl_ensures_0` | ✅ SUCCESSFUL (non-vacuous) |
| **F** SpendingLimit decrement safety | `smart_account_spending_limit_decrement.qedspec` | `src/state/policies/utils/kani_gen_spending.rs` (in-module) | `verify_decrement_impl_ensures_0` | ✅ SUCCESSFUL |

## Run

    cd ../../smart-account-program/programs/squads_smart_account_program
    cargo kani --harness verify_set_time_lock_as_authority_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness verify_change_threshold_as_authority_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness verify_approve_impl_ensures_0 --features no-entrypoint -Z stubbing
    cargo kani --harness verify_decrement_impl_ensures_0 --features no-entrypoint -Z stubbing

## Regenerate a harness scaffold from its spec

    qedgen codegen --spec <spec>.qedspec --kani-impl --kani-impl-brownfield \
        --target anchor --kani-impl-output <out>.rs
    # then re-apply the AGENT-FILL (2/2) effect (see the committed harness for the fill)

The AGENT-FILL (2/2) site = the real state mutation + validity gate (e.g.
`state.time_lock = new; state.stale_transaction_index = state.transaction_index;
state.invariant().is_ok()`) or the real method call (`state.approve(signer, …)`,
`state.decrement(amount)`). Everything else — construction, snapshots, requires/
ensures, stubs, unwind — is generated.
