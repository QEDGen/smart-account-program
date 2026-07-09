/-
Proofs.lean — user-owned preservation proofs.

`qedgen codegen` bootstraps this file once and never touches it again.
Spec.lean is regenerated; this file is durable. `qedgen check`
(and `qedgen reconcile`) flag orphan theorems (handler removed from
spec) and missing obligations (new `preserved_by` declared).
-/
import Spec

namespace SmartAccountPolicySpendingLimit

open QEDGen.Solana

-- Preservation obligations the spec expects.
-- Write each theorem against the signature generated in Spec.lean
-- (the handler's transition + the property predicate). Close with
-- tactics like `unfold`, `omega`, or `simp_all` as appropriate, or
-- `QEDGen.Solana.IndexedState.forall_update_pres` for per-account
-- invariants in Map-backed specs.
--
theorem budget_never_exceeds_limit_preserved_by_create_limit (s s' : State) (signer : Pubkey) (limit : Nat)
    (h_inv : budget_never_exceeds_limit s) (h : create_limitTransition s signer limit = some s') :
    budget_never_exceeds_limit s' := by
  unfold create_limitTransition at h; split at h
  · next hg => cases h; unfold budget_never_exceeds_limit at h_inv ⊢; dsimp; omega
  · contradiction

theorem budget_never_exceeds_limit_preserved_by_spend (s s' : State) (signer : Pubkey) (amount : Nat)
    (h_inv : budget_never_exceeds_limit s) (h : spendTransition s signer amount = some s') :
    budget_never_exceeds_limit s' := by
  unfold spendTransition at h; split at h
  · next hg => cases h; unfold budget_never_exceeds_limit at h_inv ⊢; dsimp; omega
  · contradiction

theorem budget_never_exceeds_limit_preserved_by_increase_delegation (s s' : State) (signer : Pubkey) (delta : Nat)
    (h_inv : budget_never_exceeds_limit s) (h : increase_delegationTransition s signer delta = some s') :
    budget_never_exceeds_limit s' := by
  unfold increase_delegationTransition at h; split at h
  · next hg => cases h; unfold budget_never_exceeds_limit at h_inv ⊢; dsimp; omega
  · contradiction

theorem budget_never_exceeds_limit_preserved_by_reset_period (s s' : State) (signer : Pubkey)
    (h_inv : budget_never_exceeds_limit s) (h : reset_periodTransition s signer = some s') :
    budget_never_exceeds_limit s' := by
  unfold reset_periodTransition at h; split at h
  · next hg => cases h; unfold budget_never_exceeds_limit at h_inv ⊢; dsimp; omega
  · contradiction

/-- budget_never_exceeds_limit is preserved by every operation. -/
theorem budget_never_exceeds_limit_inductive (s s' : State) (signer : Pubkey) (op : Operation)
    (h_inv : budget_never_exceeds_limit s) (h : applyOp s signer op = some s') : budget_never_exceeds_limit s' := by
  cases op with
  | create_limit limit => exact budget_never_exceeds_limit_preserved_by_create_limit s s' signer limit h_inv h
  | spend amount => exact budget_never_exceeds_limit_preserved_by_spend s s' signer amount h_inv h
  | increase_delegation delta => exact budget_never_exceeds_limit_preserved_by_increase_delegation s s' signer delta h_inv h
  | reset_period => exact budget_never_exceeds_limit_preserved_by_reset_period s s' signer h_inv h

end SmartAccountPolicySpendingLimit
