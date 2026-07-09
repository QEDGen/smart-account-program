# Finding D — spending-limit conservation bypass via delegation (VERIFIED)

**Location:** `state/policies/utils/account_tracking.rs:180`
**Severity:** HIGH (per-period spending cap is bypassable)
**Status:** reproduced against the real code — both concrete and symbolic.

## The bug

`Balances::evaluate_balance_changes` debits a token account's *balance* decrease
against `SpendingLimitV2::remaining_in_period`, but the delegate guard is inverted:

```rust
// account_tracking.rs:177-186  (comment says "Delegated amount may decrease")
(Some(post_delegate), Some(tracked_delegate)) => {
    require_eq!(post_delegate.0, tracked_delegate.0);
    require_gte!(post_delegate.1, tracked_delegate.1);   // asserts post >= pre → permits GROWTH
}
```

`require_gte!(post, pre)` PERMITS `delegated_amount` to grow and REJECTS shrinking —
the exact opposite of the comment. A `ProgramInteraction` policy can run an inner SPL
`approve` that raises `delegated_amount` on a smart-account-owned token account
(balance unchanged, so the balance check passes) **without it counting against the
spending limit**. The delegate then moves those tokens in a later tx — the per-period
cap is bypassed. Total outflow (direct spends + delegation increases) exceeds `limit`.

**Fix:** swap the operands — `require_gte!(tracked_delegate.1, post_delegate.1)` (pre >= post,
delegation may only shrink).

## Verification (both exercise the REAL `evaluate_balance_changes`)

Artifacts colocated in `account_tracking.rs`:

1. **Concrete reproducer** — `#[cfg(test)] mod inverted_delegation_repro`
   (`cargo test -p squads-smart-account-program inverted_delegation`):
   - `inverted_delegation_increase_must_be_rejected`: delegation 100 → 1_000_000,
     `evaluate_balance_changes` returns `Ok(())` instead of erroring → **FAILS = bug reproduced**.
   - `inverted_delegation_decrease_must_be_allowed`: safe decrease 100 → 50 is rejected with
     `RequireGteViolated` at line 180, `compared_values: ("50","100")` → **FAILS = inversion
     confirmed from the other side**.
   - Clock via runtime `set_syscall_stubs`; token data via `spl_token::state::Account` + `Pack`.

2. **Symbolic Kani proof** — `#[cfg(kani)] mod d_kani::delegation_increase_must_be_debited`:
   ```
   cargo kani -Z stubbing \
     --harness state::policies::utils::account_tracking::d_kani::delegation_increase_must_be_debited \
     --no-default-features --features no-entrypoint
   ```
   For symbolic `delta > 0` (balance held constant), asserts the increase is debited from
   `remaining_in_period`. **VERIFICATION: FAILED** — 1 of 5439 checks failed (the conservation
   assert), 0 undetermined, unwinding assertions SUCCESS. ~42s solve. The counterexample: any
   `delta > 0` slips through undebited. Clock via `#[kani::stub]`; token data via the same
   `Pack` recipe. unwind 40.

## Correspondence to the qedspec

Matches `formal_verification/specs/policy/spending_limit_conservation.qedspec` property `budget_never_exceeds_limit`
(`remaining <= limit`, with `increase_delegation` required to debit `remaining`). The impl
does not debit the delegation path — which is exactly what these harnesses refute.

## Notes for the Kani-on-brownfield story

- The bug lives in a **post-CPI helper**, not an entrypoint handler — so qedgen's handler-scoped
  `--kani-impl` can't reach it. The tractable shape is the **state-struct unit harness** (same
  finding as C): construct the real `Balances` + a `Pack`-built token `AccountInfo`, stub
  `Clock::get` with `#[kani::stub]` (`-Z stubbing`), call the real helper.
- Anchor SPL `AccountInfo` under Kani IS tractable here (~42s) — contrary to the pinocchio
  fixture's wire-format blowup — because the symbolic surface is tiny (one `delta`) and the
  account is built via `Pack`, not `deserialize`.
- Standalone harness crates hit cargo dependency-hell (spl-token-2022 vs solana-program skew);
  colocating the harness **inside** the program crate (reusing its Cargo.lock) is required.
