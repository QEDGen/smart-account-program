# Kani harness — class C (Settings well-formedness)

Impl-targeted bounded proof that the two scalar settings mutators preserve
`Settings::invariant()`. Verifies the **real** program code (`anchor 0.29 +
solana 1.17`), not a model.

## Run

```bash
cd formal_verification/kani
cargo kani                 # both harnesses (~8 min, unwind 40)
cargo kani --harness c_proofs::change_threshold_preserves_wellformed
```

Requires `cargo-kani` (tested with 0.67.0).

## What it proves

For a symbolic, well-formed `Settings` with ≤3 signers, after the real state
effect of each mutator + the real `invariant()?` gate, on success:

- `change_threshold_as_authority` → `threshold > 0`, `threshold ≤ num_voters`
  (anti-lockout, checked against an **independent** voter recount),
  `stale_transaction_index ≤ transaction_index`.
- `set_time_lock_as_authority` → `time_lock ≤ MAX_TIME_LOCK`,
  `stale_transaction_index ≤ transaction_index`.

Corresponds to `smart_account_settings_wellformed.qedspec`, property `well_formed`.

## Result

`2 successfully verified harnesses, 0 failures` (0 of 2544 checks failed),
unwind 40, ~476s. **Non-vacuity confirmed by mutation:** tightening the
anti-lockout bound to strict `<` is refuted by Kani at `threshold == num_voters`.

## Scope / bounds

- **Bounded** at ≤3 signers and unwind 40 (32-byte Pubkey `memcmp` in the
  dup-check dominates) — same bounded-assurance class as Certora's FV (≤3 loop
  unroll). Lean would be needed for an unbounded signer set; deferred.
- Models the **state effect + `invariant()` gate** of each handler, not the
  Anchor `Context` (signer / `has_one` authorization) — orthogonal to
  well-formedness. Extending to the full symbolic `Context` is the heavier
  wiring flagged in `.qed/plan/tier0-derisk.md`.
- This is a **reconfirmation** of Certora's P-06, not a novel finding — it is
  the Tier-0 warm-up that de-risks the Kani-on-brownfield path end to end.
