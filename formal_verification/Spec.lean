import QEDGen.Solana.Account
import QEDGen.Solana.Cpi
import QEDGen.Solana.State
import QEDGen.Solana.Valid

namespace SmartAccountPolicySpendingLimit

open QEDGen.Solana

inductive Status where
  | Uninitialized
  | Active
  deriving Repr, DecidableEq, BEq

structure State where
  limit : Nat
  remaining : Nat
  status : Status
  deriving Repr, DecidableEq, BEq

def create_limitTransition (s : State) (signer : Pubkey) (limit : Nat) : Option State :=
  if s.status = .Uninitialized ∧ limit > 0 then
    some { s with limit := limit, remaining := limit, status := .Active }
  else none

def spendTransition (s : State) (signer : Pubkey) (amount : Nat) : Option State :=
  if s.status = .Active ∧ amount ≤ s.remaining ∧ amount ≤ s.remaining then
    some { s with remaining := s.remaining - amount, status := .Active }
  else none

def increase_delegationTransition (s : State) (signer : Pubkey) (delta : Nat) : Option State :=
  if s.status = .Active ∧ delta ≤ s.remaining ∧ delta ≤ s.remaining then
    some { s with remaining := s.remaining - delta, status := .Active }
  else none

def reset_periodTransition (s : State) (signer : Pubkey) : Option State :=
  if s.status = .Active then
    -- NOTE: patched from generated `remaining := limit` (qedgen Lean codegen lowers
    -- the effect-RHS field reference to an unqualified `limit`, undefined here since
    -- reset_period has no `limit` parameter). The intended semantics is `s.limit`.
    some { s with remaining := s.limit, status := .Active }
  else none

inductive Operation where
  | create_limit (limit : Nat)
  | spend (amount : Nat)
  | increase_delegation (delta : Nat)
  | reset_period
  deriving Repr, DecidableEq, BEq

def applyOp (s : State) (signer : Pubkey) : Operation → Option State
  | .create_limit limit => create_limitTransition s signer limit
  | .spend amount => spendTransition s signer amount
  | .increase_delegation delta => increase_delegationTransition s signer delta
  | .reset_period => reset_periodTransition s signer

def budget_never_exceeds_limit (s : State) : Prop := s.remaining ≤ s.limit

-- Preservation proofs for `budget_never_exceeds_limit` live in the user-owned
-- Proofs.lean (per qedgen's ownership model). The property predicate above is the
-- contract they satisfy.

-- ============================================================================
-- Abort conditions — operations must reject under specified conditions
-- ============================================================================

theorem create_limit_aborts_if_ZeroLimit (s : State) (signer : Pubkey) (limit : Nat)
    (h : ¬(limit > 0)) : create_limitTransition s signer limit = none := by
  unfold create_limitTransition
  rw [if_neg (fun hg => h hg.2)]

theorem spend_aborts_if_LimitExceeded (s : State) (signer : Pubkey) (amount : Nat)
    (h : ¬(amount ≤ s.remaining)) : spendTransition s signer amount = none := by
  unfold spendTransition
  rw [if_neg (fun hg => h hg.2.1)]

theorem increase_delegation_aborts_if_LimitExceeded (s : State) (signer : Pubkey) (delta : Nat)
    (h : ¬(delta ≤ s.remaining)) : increase_delegationTransition s signer delta = none := by
  unfold increase_delegationTransition
  rw [if_neg (fun hg => h hg.2.1)]

-- ============================================================================
-- Cover properties — reachability (existential proofs)
-- ============================================================================

/-- spend_path — trace [create_limit, spend] is reachable. -/
theorem cover_spend_path : ∃ (s0 : State) (signer : Pubkey),
    ∃ (v0_0 : Nat), ∃ (s1 : State), create_limitTransition s0 signer v0_0 = some s1 ∧
      ∃ (v1_0 : Nat), spendTransition s1 signer v1_0 ≠ none := by
  let pk : Pubkey := ⟨0, 0, 0, 0⟩
  let s0 : State := ⟨0, 0, .Uninitialized⟩
  let s1 : State := ⟨1, 1, .Active⟩
  exact ⟨s0, pk, 1, s1, by decide, 1, by decide⟩

/-- delegate_path — trace [create_limit, increase_delegation] is reachable. -/
theorem cover_delegate_path : ∃ (s0 : State) (signer : Pubkey),
    ∃ (v0_0 : Nat), ∃ (s1 : State), create_limitTransition s0 signer v0_0 = some s1 ∧
      ∃ (v1_0 : Nat), increase_delegationTransition s1 signer v1_0 ≠ none := by
  let pk : Pubkey := ⟨0, 0, 0, 0⟩
  let s0 : State := ⟨0, 0, .Uninitialized⟩
  let s1 : State := ⟨1, 1, .Active⟩
  exact ⟨s0, pk, 1, s1, by decide, 1, by decide⟩

/-- mixed_path — trace [create_limit, spend, increase_delegation, reset_period] is reachable. -/
theorem cover_mixed_path : ∃ (s0 : State) (signer : Pubkey),
    ∃ (v0_0 : Nat), ∃ (s1 : State), create_limitTransition s0 signer v0_0 = some s1 ∧
      ∃ (v1_0 : Nat), ∃ (s2 : State), spendTransition s1 signer v1_0 = some s2 ∧
        ∃ (v2_0 : Nat), ∃ (s3 : State), increase_delegationTransition s2 signer v2_0 = some s3 ∧
reset_periodTransition s3 signer ≠ none := by
  -- Witness patched: the generator picked limit=1 then spent it all, leaving
  -- remaining=0 so the delegation step was infeasible. Use limit=2 (spend 1,
  -- delegate 1) so every step of the trace is reachable.
  let pk : Pubkey := ⟨0, 0, 0, 0⟩
  let s0 : State := ⟨0, 0, .Uninitialized⟩
  let s1 : State := ⟨2, 2, .Active⟩
  let s2 : State := ⟨2, 1, .Active⟩
  let s3 : State := ⟨2, 0, .Active⟩
  exact ⟨s0, pk, 2, s1, by decide, 1, s2, by decide, 1, s3, by decide, by decide⟩

end SmartAccountPolicySpendingLimit
