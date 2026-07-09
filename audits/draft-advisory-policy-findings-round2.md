# Responsible Disclosure `Squads-Protocol/smart-account-program` - 1 HIGH, 2 MEDIUM (deeper sweep)

**Affected versions:** 0.1.0
**Patched versions:** None
**Date of report:** 2026-06-02
**Reporter:** Shek Dev (me@shek.dev)
**Reviewed commit:** `80bf1f7ad28fd1176c364879776982730b8e9c80`

---

## TL;DR

A second pass over the whole program (not only the policy module) found three more issues beyond the first report. All three are in the policy module, which post-dates the program's prior audit; the previously reviewed core (consensus, voting, buffers, batches, the sync/async execution engine) was re-swept and came back clean. All three are reproduced live against the running program with an anchor-ts harness, no production code changed.

| # | Finding | Severity | Location | Evidence |
|---|---------|:--------:|----------|----------|
| **A** | ProgramInteraction hook signs an arbitrary CPI as the global `HOOK_AUTHORITY` | **HIGH** | `program_interaction.rs:408-481` | live drain of a token account |
| **B** | `SettingsChange` policy does not persist its mutation | **MED** | `settings_change.rs:279-332` | live: success but no-op on-chain |
| **C** | Async execute skips the SpendingLimit destination allowlist | **MED** | `transaction_execute.rs:198` | live: lands at a removed destination |

---

## Finding A - ProgramInteraction hook signs an arbitrary CPI as the global `HOOK_AUTHORITY`

> **Severity:** HIGH (precondition-gated)
> **Location:** `program_interaction.rs:408-481` (`Hook::execute`), `seeds.rs:17,27`, `errors.rs:176`

**Mechanism.** A `ProgramInteraction` policy hook carries a `program_id`, `instruction_data`, and accounts chosen by the policy author. `Hook::execute` builds that CPI, force-marks any hook account equal to `HOOK_AUTHORITY` as a signer, and invokes it with `&[&[SEED_HOOK_AUTHORITY]]`:

```rust
let meta = if account.key == &HOOK_AUTHORITY_PUBKEY { AccountMeta::new_readonly(*account.key, true) } ... ;
let instruction = Instruction { program_id: self.program_id, accounts: account_metas, data: instruction_data };
invoke_signed(&instruction, &[hook_accounts, instruction_accounts].concat(), &[&[SEED_HOOK_AUTHORITY]])?;
```

The signature is valid because `HOOK_AUTHORITY_PUBKEY == create_program_address([SEED_HOOK_AUTHORITY], crate::ID)` (asserted in `seeds.rs`), so the program will sign **any** instruction, to **any** program, with **any** data, as `HOOK_AUTHORITY`. Two facts make it worse:

- `SEED_HOOK_AUTHORITY` is a single global constant with no per-settings component, so every smart account's hooks sign as the **same** authority (cross-tenant).
- The guard `ProgramInteractionHookAuthorityCannotBePartOfHookAccounts` (`errors.rs:176`), meant to forbid exactly this, is defined but referenced nowhere.

**Impact.** Anything `HOOK_AUTHORITY` controls can be exercised by any policy author who attaches a hook. Kill-chain:

1. A token account `T` is owned by `HOOK_AUTHORITY` (e.g. a custody or routing integration).
2. An actor adds a `post_hook` of `SPL Token Transfer(amount)` listing `T`, the attacker account, and `HOOK_AUTHORITY`.
3. On execution the program signs the transfer as `T`'s owner, moving funds out with no owner signature.

This generalizes to any instruction gated on a `HOOK_AUTHORITY` signature. HIGH not CRITICAL because realized loss requires `HOOK_AUTHORITY` to control value somewhere; the signing capability itself is unconditional.

**Proof of concept.** `tests/suites/instructions/hookAuthorityDrain.ts` funds a `HOOK_AUTHORITY`-owned token account with 1,000,000,000, attaches an SPL `Transfer` post-hook, and executes via `executePolicyPayloadSync`. Result: attacker `0 -> 750,000,000`, victim `1,000,000,000 -> 250,000,000`, no owner signature.

**Remediation.** Wire the existing guard so a hook account equal to `HOOK_AUTHORITY_PUBKEY` is rejected; with it live, the program never signs as `HOOK_AUTHORITY` for policy-controlled instructions. Better: reconsider whether a global hook authority should exist, and if so derive it per settings (seed includes the settings key) and constrain the `program_id`/`data` a hook may carry.

---

## Finding B - `SettingsChange` policy does not persist its mutation

> **Severity:** MEDIUM (governance integrity)
> **Location:** `settings_change.rs:279-332` (`execute_payload`)

**Mechanism.** `execute_payload` builds an `Account<Settings>` from a remaining-account `AccountInfo`, applies the action (e.g. `AddSigner`), reallocs, and emits a success event, but never serializes `Settings` back (`exit` / `try_serialize` is not called). Because `Settings` is a remaining account, not an Anchor `#[account]` field, Anchor's serialize-on-exit does not run, so the change is dropped on return.

**Impact.** The policy returns success, consumes rent, and emits a "change applied" event while the on-chain `Settings` is unchanged. State and events diverge, and any governance control built on a `SettingsChange` policy (rotating a signer, changing a threshold) silently no-ops while appearing to succeed.

**Proof of concept.** `tests/suites/instructions/settingsChangePolicy.ts` executes `AddSigner` through a `SettingsChange` policy (returns success, consumes rent), then reads `Settings` and confirms the new signer is absent.

**Remediation.** Serialize the mutated `Settings` at the end of `execute_payload` (`settings.exit(&crate::ID)`), matching the first-class settings instructions.

---

## Finding C - Async execute skips the SpendingLimit destination allowlist

> **Severity:** MEDIUM (policy bypass; gated on a pre-approved async transfer)
> **Location:** `transaction_execute.rs:198`, `spending_limit_policy.rs`

**Mechanism.** The destination allowlist is enforced by `validate_payload` (`destinations.contains(payload.destination)`), which runs at async **create** and on the **sync** execute path, but not on the **async** execute path (which calls `policy.execute` directly). The async path's only destination check is `validate_accounts`, which confirms the destination token account is owned by `payload.destination` but not that `payload.destination` is still allowed.

**Impact.** Tightening the allowlist (removing a destination) does not stop an already-approved async transfer to that destination. The same transfer via the sync path is correctly rejected, so enforcement is inconsistent across paths. `PolicyUpdate` marks the prior async transaction stale, but stale-but-Approved transactions remain executable (as in Finding 2 of the first report), so it still lands.

**Proof of concept.** `tests/suites/instructions/policyDestinationRecheck.ts` allows D1, creates and approves an async transfer to D1, removes D1 via `PolicyUpdate` (allowlist becomes `[D2]`), then executes. Funds land at D1; the sync path to D1 is rejected.

**Remediation.** Call `validate_payload` (or the destination check) on the async execute path so both paths enforce the allowlist identically.

---

## Reproduction

The three anchor-ts suites under `tests/suites/instructions/` drive the real instructions via the SDK and assert the vulnerable behavior, so all are green on the reviewed commit (production code unchanged).

```bash
# validator with the program (built --features testing) + noop fixture
solana-test-validator --reset --quiet \
  --bpf-program noopb9bkMVfRPU8AsbpTUg8AQkHtKwMYZiFUjNRtMmV tests/fixtures/noop.so &
solana program deploy target/deploy/squads_smart_account_program.so --program-id test-program-keypair.json
cp test-program-keypair.json target/deploy/squads_smart_account_program-keypair.json
( cd sdk/smart-account && npx tsc )
npx mocha --node-option require=ts-node/register --extension ts -t 1000000 tests/repro_index.ts
```

`create_program_address([SEED_HOOK_AUTHORITY], crate::ID) == HOOK_AUTHORITY_PUBKEY` holds for both the testing and mainnet configs, so Finding A is not specific to the test build.

---

## Coordination

Reported privately via the repository's GitHub security advisory, alongside the first report. Happy to share the reproducer suites into the advisory's private fork and review fixes. Please keep embargoed until a fix is deployed.

**Credits:** @abishekk92 - Reporter
