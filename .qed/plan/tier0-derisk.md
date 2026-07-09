# Tier 0 de-risk — impl-Kani wiring cost (measured)

Spec: `formal_verification/specs/settings/wellformed.qedspec` (class C, 2 scalar mutators).
`qedgen check` → clean (0 warn; `auth` binds once `settings_authority` added to State).
`qedgen codegen --kani-impl` → 2 harnesses in `kani_impl.rs`. Findings below.

## A. Brownfield wiring cost — the question we asked

The generator assumes the **greenfield qedgen convention** (one Accounts struct per
handler, handler is an `&mut self` method taking bare params). The real Anchor program
does not match on three axes. Per targeted handler:

1. **Accounts-struct redirect.** Generated `build_*` returns `crate::ChangeThresholdAsAuthority`
   / `crate::SetTimeLockAsAuthority` / `crate::InitializeSettings`. Real: the two mutators
   **share** `crate::ExecuteSettingsTransactionAsAuthority`; initialize → `crate::CreateSmartAccount`.
   → hand-redirect the return type. (4 settings mutators collapse to 1 real struct — so this
   amortizes: build the symbolic context **once**, reuse across all four.)
2. **Call-shape rewrite.** Generated `accounts.handler(new_threshold)`. Real is an associated
   fn: `ExecuteSettingsTransactionAsAuthority::change_threshold(ctx: Context<Self>,
   ChangeThresholdArgs { new_threshold, memo: None })` returning `Result<()>`. → build a
   `Context<…>` and construct the `{Xxx}Args` struct (bare param → args field + `memo: None`).
3. **Symbolic-context construction (the dominant cost).** The `todo!()` ctor must assemble a
   real Anchor `Account<'info, Settings>` / `Signer` / `Option<Program<System>>` over symbolic
   `AccountInfo` (lifetimes, lamports `RefCell`, owner = program id, borsh-serialized symbolic
   `Settings` in the data buffer). This is exactly the boundary **Certora harnessed at** too —
   it's the irreducible cost of impl-level Solana verification, not a qedgen gap.

**Verdict:** the wiring is a **reusable symbolic-`Context` builder per Accounts struct** (~1
nontrivial builder shared by all four settings mutators) + ~3 mechanical edits per handler.
The dominant cost is item 3 and it is one-time-per-struct, so the marginal cost of each
additional handler on the same struct is small. This is tractable but **not** the "fill a
ctor skeleton" the greenfield generator implies — the call shape (`Context` + `Args` +
associated fn) needs a brownfield-Anchor mode.

## B. Codegen bug found (bonus, independent of brownfield)

The generated harness references **unbound identifiers** and would not compile even in the
greenfield case:

- L95 `kani::assume((new_threshold > 0) && (new_threshold <= s.num_voters));` — `s` unbound.
- L102 `... (post_threshold <= post_num_voters)) && (post_stale_transaction_index <= post_transaction_index)`
  — `post_num_voters`, `post_transaction_index` never declared.

**Root cause:** `kani_impl/harness.rs::collect_snapshot_fields` = `modifies` ∪ effect-LHS ∪
CPI-binder-caller-fields. It **omits fields referenced only in `requires`/`ensures`**
(here `num_voters`, `transaction_index` are read-only). Two symptoms:
1. read-only ensures/requires fields aren't snapshotted → unbound `post_<f>` in the assert;
2. the requires→assume lowering (`collect_full_guard`) emits the spec-model prefix `s.<f>`
   instead of the harness `pre_<f>`.

**Fix (mirrors the v2.27 CPI-binder patch at harness.rs:455-464):** extend the snapshot set
to the union of field identifiers appearing in each handler's `requires` **and** `ensures`
expressions; and route the assume through a `pre_`-prefixed lowering.

**STATUS: FIXED in qedgen** (kani_impl/harness.rs). `collect_snapshot_fields` now also scans
the rendered `requires` (`pre.`) and `ensures` (`pre.`/`post.`) strings; new
`rewrite_state_var_to_pre` turns the assume's `s.<field>` → `pre.<field>` (token-aware, no
regex). Regression test `read_only_requires_ensures_fields_are_snapshotted` added; 1101 bin
unit tests + kani/codegen snapshots green, zero snapshot drift. Regenerated C harness confirms:
`let pre_num_voters = accounts.settings.num_voters;` + `kani::assume(... <= pre_num_voters)`.

## Net

De-risk succeeded: the brownfield wiring is bounded and amortizable (Tier 0 is viable), and
the pass surfaced a real impl-Kani snapshot-inference bug that blocks any spec whose
invariant reads a field it doesn't write — i.e. **most well-formedness invariants**. Fix B
before scaling C/A/B specs, else every generated harness needs hand-patching for unbound vars.

## C — proven end to end (cargo kani green)

- **Kani-on-brownfield is tractable.** A smoke proof confirmed `cargo kani` compiles the real
  `anchor 0.29 + solana 1.17` program crate and verifies (the biggest unknown — resolved green).
- **C verified against the real code.** `formal_verification/kani/` — both mutator harnesses
  (`change_threshold` / `set_time_lock`) exercise the REAL `Settings::invariant()` + the real
  2-line state effect. `2 verified, 0 failures` (0/2544 checks), unwind 40, ~476s.
- **Non-vacuous (mutation-tested).** Tightening the anti-lockout bound to strict `<` makes Kani
  refute it at `threshold == num_voters` — the branch is live, the assert real.
- **Key wiring learning (revises item A3).** The tractable brownfield shape is NOT "build a full
  symbolic Anchor `Context`". It is: construct a symbolic **state struct** (`Settings`),
  replicate the handler's short state effect, and call the **real `invariant()`/pure logic**.
  The Context (signer/`has_one`) is authorization, orthogonal to well-formedness. This is a
  candidate qedgen **brownfield-Anchor codegen mode**: emit a state-struct harness, not the
  `build_*()` + `accounts.handler(...)` Context harness that doesn't match real Anchor.
- **Bounds.** ≤3 signers, unwind 40 (32-byte Pubkey `memcmp` dominates) — same bounded-assurance
  class as Certora. Unbounded signer sets → Lean (deferred).
