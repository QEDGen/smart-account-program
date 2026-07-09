# Spec sources

The `.qedspec` files backing the impl-Kani verification, grouped by the on-chain
account struct each one models. See [`../VERIFICATION.md`](../VERIFICATION.md) for
the property ↔ harness ↔ proof table.

```
settings/   mirror.qedspec       Settings struct mirror (state-driven ctor) — property C
            wellformed.qedspec   Settings::invariant() well-formedness (prototype lane, formal_verification/kani/)
proposal/   approve.qedspec      A5b  vote-exclusivity
            consensus.qedspec    A4 / Reject / Cancel  threshold soundness
            dedup.qedspec        A5a  no double-approval (pragma kani_reject)
policy/     spending_limit_decrement.qedspec      F        decrement safety
            spending_limit_reset.qedspec          F-reset  reset_if_needed panic-freedom (pragma kani_panic_free)
            spending_limit_allowlist.qedspec      C-gate   destination allowlist soundness
            spending_limit_conservation.qedspec   Finding D  delegation conservation (ADT model)
            hook_authority.qedspec                         hook-authority guard (WIP)
```

## One spec per invocation

qedgen resolves exactly **one** logical spec per run. These are *independent*
specs — distinct `spec` name, distinct `state {}`, per-property pragmas — not
fragments of a single spec, so each is driven by its own explicit `--spec <file>`:

    qedgen check   --spec formal_verification/specs/settings/mirror.qedspec

    qedgen codegen --spec formal_verification/specs/proposal/consensus.qedspec \
        --kani-impl --kani-impl-brownfield --target anchor \
        --kani-impl-output <harness>.rs
    # then re-apply the AGENT-FILL (2/2) effect — see the committed harness.

Do **not** pass a directory as `--spec`. A directory argument makes qedgen read
every `.qedspec` under it and merge them as *fragments of one spec* — which fails
here on the conflicting states/handlers. Always name the file.
