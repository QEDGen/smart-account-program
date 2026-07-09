# Squads Smart Account — Policy module security advisory (draft)

> DRAFT security advisory in `SECURITY.md` format. Submit via **security@sqds.io** with
> your GitHub username; do **not** open a public issue. Title prefixes follow the
> `SECURITY.md` "bounty accounting" severity phrases.

## Summary

| # | Finding | File | Bounty tier (impact) | Risk-adjusted | Repro |
|---|---------|------|----------------------|---------------|-------|
| 1 | **Inverted delegation guard** — policy spending-limit bypass | `account_tracking.rs:180` | Steal Funds ($300k) | **HIGH** (gated) | red |
| 2 | Minority can cancel a quorum-approved transaction | `proposal_vote.rs` / `proposal.rs` | Freeze ($200k) spirit | MED (maybe WAI) | green (char.) |
| 3 | PolicyUpdate over-allocates (realloc size double-count) | `settings.rs:660` / `policy.rs:97` | none | LOW | green (char.) |
| 4 | PolicyUpdate skips the `accumulate_unused` start-bump | `settings.rs:611-614` | Settings Mod ($10k) | LOW–MED | green (char.) |

**Reporter:** _<your GitHub username>_ · **Component:** `squads_smart_account_program` (policy module + core voting)

### Shared scope note
- **Net-new vs prior audits.** Certora (v0.1, Jan 2025, scope `squads_smart_account_program/*`)
  reviewed the multisig core + *legacy* spending limits and explicitly excluded
  `AddSpendingLimit`/`RemoveSpendingLimit` from formal verification; it has zero coverage of the
  policy module (`program_interaction` / `account_tracking` / `SpendingLimitV2` / delegation
  tracking). OtterSec produced a single unrelated suggestion (`OS-SSA-SUG-00`). Findings 1, 3, 4
  live in policy code that post-dates both audits, so they are not "listed in the audit reports"
  or "already known weaknesses". Finding 2 is in core voting.
- **Bounty-doc scope is stale.** `SECURITY.md` "In Scope" names the older "Squads V3" program.
  Confirm the smart-account program + policy module are within current bounty scope.

### Running the reproducers
All are `#[cfg(test)]` modules in the program crate (production code unchanged). The repo pins
Rust 1.75.0 but that toolchain is incompletely installed locally; 1.76.0 is the closest complete one:

```
cargo +1.76.0 test -p squads-smart-account-program \
  inverted_delegation cancel_minority_veto realloc_oversize accumulate_retroactive -- --nocapture
```

Finding 1 drives the real `evaluate_balance_changes`, so it FAILS red on the vulnerable tree and turns
green once the fix is applied — a true regression test. Findings 2, 3, 4 are characterization tests
(green) that document the mechanism on the current tree; their fixes live at call sites that a unit
test can't exercise without a live runtime (realloc) or that the test bypasses (settings.rs path),
so those fixes are validated by code review, not by the test flipping.

---

## Finding 1 — [being able to steal funds] Inverted delegation-amount guard lets a ProgramInteraction policy bypass its spending limit

- **Severity:** HIGH (Steal Funds tier by impact ceiling; precondition-gated). Conservative floor: Settings/Module Modification.
- **Location:** `src/state/policies/utils/account_tracking.rs:180`, `Balances::evaluate_balance_changes`

### Mechanism
Lines 169–186, the `(Some, Some)` delegate arm:
```rust
// Ensure the delegate, and authority have not changed. Delegated amount may decrease
require_eq!(post_delegate.0, tracked_delegate.0);   // delegate key unchanged — OK
require_gte!(post_delegate.1, tracked_delegate.1);  // BUG: post >= pre — allows GROWTH
```
`require_gte!(post, pre)` permits the SPL `delegated_amount` to **increase** and rejects
decreases — the opposite of the comment and of the spending-limit's purpose. The balance check
(lines 142–157) only inspects `amount`; an SPL `approve` raises `delegated_amount` without
changing `amount`, so it passes the balance check and the inverted guard waves the increase through.

### Preconditions (why HIGH, not CRITICAL)
1. The token account must **already have a delegate** — the policy path can't create the first one
   (`None→Some` is rejected at line 183); the standing delegation comes from an earlier multisig tx.
2. The delegate **key is pinned** (line 179) — an attacker can only inflate the *existing*
   delegate's allowance, so must control/benefit from that delegate.
3. The policy needs a spending limit (else `evaluate_balance_changes` never runs) and its
   `instructions_constraints` must permit the inner `approve`.
4. The actor is a **policy signer** exceeding their granted bound.

### Impact / kill-chain
1. Multisig token account `T` (owned by the smart-account PDA) has delegate `D`, amount `X`.
2. A policy signer executes a ProgramInteraction policy (spending limit on `T`'s mint) with one inner
   ix: `approve(T, D, X')`, `X' ≫ X`.
3. `T.amount` is unchanged → balance check passes; inverted guard accepts the increase → `Ok`.
4. In a **separate** tx, `D` transfers up to `X'` out of `T` directly via SPL token — no multisig
   interaction, unmetered by any policy. Funds leave beyond the owner-authorized per-period cap.

### Reproducer
`account_tracking.rs` → `inverted_delegation_repro` (drives the real `evaluate_balance_changes`).
Observed: increase 100→1,000,000 returns `Ok(())` (bypass); decrease 100→50 returns
`Err(RequireGteViolated)` with `error_origin: account_tracking.rs line 180, compared_values ("50","100")`.

### Fix
```rust
- require_gte!(post_delegate.1, tracked_delegate.1);   // post >= pre (allows growth)
+ require_gte!(tracked_delegate.1, post_delegate.1);   // pre  >= post (delegation may only shrink)
```
Defense-in-depth: charge `(post_delegated − pre_delegated)` against the matching spending limit so a
policy may *re-delegate within budget* rather than only being blocked.

---

## Finding 2 — [being able to freeze funds] A minority faction can cancel a quorum-approved transaction

- **Severity:** MEDIUM (liveness/griefing; **may be intended** Squads cancel semantics).
- **Location:** `src/instructions/proposal_vote.rs:160-204`, `src/state/proposal.rs:98-113`

### Mechanism
`Proposal::cancel` flips status to `Cancelled` once `cancelled.len() >= threshold` and never checks
that a canceller previously approved. `VoteOnProposal::validate` (Cancel arm) requires only
`status == Approved` + `Permission::Vote`. A threshold-sized faction that abstained or rejected can
veto a quorum-approved transaction during its time-lock window.

### Impact
Liveness/governance only — no theft. Composes with the documented "stale-but-Approved value
transactions remain executable" rule (`transaction_execute.rs:93`): cancel is the only counter to
those, so cancel-quorum gates whether approved value txs land.

### Reproducer
`proposal.rs` → `cancel_minority_veto_repro` (green/characterization): an `Approved` proposal with
approvers `{a1,a2}` is cancelled to `Cancelled` by a disjoint faction `{c1,c2}`.

### Recommendation
Confirm intent. To require approver-only cancel:
```rust
require!(self.has_voted_approve(signer).is_some(), SmartAccountError::Unauthorized);
```
Otherwise pin the any-voter-cancel model as an explicit documented invariant.

---

## Finding 3 — PolicyUpdate over-allocates the policy account (realloc size double-count)

- **Severity:** LOW (rent over-charge always; update-DoS only for very large policies). No bounty tier.
- **Location:** `src/state/settings.rs:591,657-663`; `src/state/policies/policy_core/policy.rs:88-105`

### Mechanism
`realloc_if_needed`'s 3rd param is `policy_data_length`, fed into `Policy::size(n, policy_data_length)`.
PolicyCreate passes the raw `policy_specific_data_size` (correct). PolicyUpdate passes the **total**
`policy_size = Policy::size(n, data)` as that arg, so the account grows to
`Policy::size(n, Policy::size(n, data)) = 2·overhead + data` — the fixed overhead counted twice.

### Impact
- Always: one-time over-allocation of one fixed overhead per policy on first update (rent over-charge).
- Update DoS (conditional): if a single update's growth exceeds `MAX_PERMITTED_DATA_INCREASE`
  (10,240 B) the realloc CPI fails — reachable for policies with very large signer sets (hundreds) or
  near the cap. No state corruption / no fund loss.

### Reproducer
`policy.rs` → `realloc_oversize_repro` (green characterization; pure size arithmetic). Observed
(`n=3, data=200`): requested `698` vs correct `449` — over by `249` (one fixed overhead,
`Policy::size(3,0)`).

### Fix
```rust
// settings.rs PolicyUpdate realloc_if_needed call
- ..., signers.len(), policy_size, ...
+ ..., signers.len(), policy_specific_data_size, ...
```

---

## Finding 4 — [being able to change module settings] PolicyUpdate skips the `accumulate_unused` start-bump → retroactive allowance lump

- **Severity:** LOW–MEDIUM (Settings/Module Modification tier; authority-gated, budget-bounded).
- **Location:** `src/state/settings.rs:611-614` (update) vs `:498-509` (create guard);
  `spending_limit_policy.rs:97-122` (`to_policy_state`); `spending_limit_v2.rs:142-181` (`reset_if_needed`)

### Mechanism
PolicyCreate bumps an `accumulate_unused` limit's `start` to `now` when `start < now`
("to avoid unintended accumulated usage"), so `to_policy_state` records `last_reset = now`.
PolicyUpdate performs no such bump → `last_reset = start` (past). The next `reset_if_needed(now)`
then accumulates every elapsed period at once (`remaining += max_per_period * periods_passed`).

### Impact
The first use after an accumulate-policy update unlocks many periods' allowance in one shot instead
of per-period metering. Authority-gated (requires policy-update authority) and budget-bounded (capped
at the lifetime budget by `SpendingLimitV2::invariant`); a metering bypass, not direct theft.

### Reproducer
`spending_limit_v2.rs` → `repro_policy_update_accumulate_retroactive_lump` (green/characterization).
Create-path state (`last_reset = now`) → `remaining = 100` (one period); update-path state
(`last_reset = past start`) → `remaining = 1100` (11 periods) after first `reset_if_needed`.

### Fix
Mirror the create-time guard in the PolicyUpdate SpendingLimit branch — bump `start` to `now` when
`accumulate_unused && start < now` before `to_policy_state`.

---

## Consolidated fixes (3 lines / 1 block)

1. **F1** `account_tracking.rs:180` — swap operands: `require_gte!(tracked_delegate.1, post_delegate.1)`.
2. **F3** `settings.rs:660` — pass `policy_specific_data_size` instead of `policy_size`.
3. **F4** `settings.rs:611-614` — bump `start` to `now` for accumulate limits before `to_policy_state` (mirror `:498-509`).
4. **F2** — product/governance decision; pin intent rather than a mechanical patch.
