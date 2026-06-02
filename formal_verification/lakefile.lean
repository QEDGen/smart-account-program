import Lake
open Lake DSL

package policy_spending_limitProofs

require qedgenSupport from
  "./lean_solana"

@[default_target]
lean_lib Policy_spending_limitSpec where
  roots := #[`Spec, `Proofs]
