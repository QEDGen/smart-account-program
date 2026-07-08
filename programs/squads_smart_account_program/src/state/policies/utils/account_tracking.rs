use anchor_lang::{prelude::*, Ids};
use anchor_spl::token_interface::{TokenAccount, TokenInterface};

use crate::{
    errors::SmartAccountError, state::policies::utils::spending_limit_v2::SpendingLimitV2,
};

pub struct TrackedTokenAccount<'info> {
    pub account: &'info AccountInfo<'info>,
    pub balance: u64,
    pub delegate: Option<(Pubkey, u64)>,
    pub authority: Pubkey,
}

pub struct TrackedExecutingAccount<'info> {
    pub account: &'info AccountInfo<'info>,
    pub lamports: u64,
}

pub struct Balances<'info> {
    pub executing_account: TrackedExecutingAccount<'info>,
    pub token_accounts: Vec<TrackedTokenAccount<'info>>,
}

/// Pre-check the balances of the executing account and any token accounts that are owned by it
pub fn check_pre_balances<'info>(
    executing_account: Pubkey,
    accounts: &'info [AccountInfo<'info>],
) -> Balances<'info> {
    let mut tracked_token_accounts = Vec::with_capacity(accounts.len());

    // Get the executing account info
    let executing_account_info = accounts
        .iter()
        .find(|account| account.key() == executing_account)
        .unwrap();

    // Track the executing account
    let tracked_executing_account = TrackedExecutingAccount {
        account: executing_account_info,
        lamports: executing_account_info.lamports(),
    };

    // Iterate over all accounts and track any given token accounts that are
    // owned by the executing account
    let token_program_ids = TokenInterface::ids();
    for account in accounts {
        // Only track accounts owned by a token program and that are writable
        if token_program_ids.contains(&account.owner) && account.is_writable {
            // This may fail for accounts that are not token accounts, so skip if it does
            let Ok(token_account) = InterfaceAccount::<TokenAccount>::try_from(account) else {
                continue;
            };
            // Only track token accounts that are owned by the executing account
            if token_account.owner == executing_account {
                let balance = token_account.amount;
                let delegate = if let Some(delegate_key) = Option::from(token_account.delegate) {
                    Some((delegate_key, token_account.delegated_amount))
                } else {
                    None
                };
                let authority = token_account.owner;

                // Add the token account to the tracked token accounts
                tracked_token_accounts.push(TrackedTokenAccount {
                    account,
                    balance,
                    delegate,
                    authority,
                });
            }
        }
    }

    Balances {
        executing_account: tracked_executing_account,
        token_accounts: tracked_token_accounts,
    }
}

impl<'info> Balances<'info> {
    /// Evaluate balance changes against the spending limits
    pub fn evaluate_balance_changes(
        &self,
        spending_limits: &mut Vec<SpendingLimitV2>,
    ) -> Result<()> {
        // Get the current timestamp
        let current_timestamp = Clock::get()?.unix_timestamp;

        // Check the executing accounts lamports
        let current_lamports = self.executing_account.account.lamports();

        // Check the SOL spending limit
        // Note: Assumes spending limits have been deduplicated, and no two spending limits can have the same mint
        if let Some(spending_limit) = spending_limits.iter_mut().find(|spending_limit| {
            spending_limit.mint() == Pubkey::default()
                && spending_limit.is_active(current_timestamp).is_ok()
        }) {
            // Ensure the executing account doesn't have less lamports than the allowed change
            let minimum_balance = self
                .executing_account
                .lamports
                .saturating_sub(spending_limit.remaining_in_period());
            require_gte!(
                current_lamports,
                minimum_balance,
                SmartAccountError::ProgramInteractionInsufficientLamportAllowance
            );
            // If the executing account has a lower balance than before, decrement the spending limit
            if current_lamports < self.executing_account.lamports {
                spending_limit.decrement(self.executing_account.lamports - current_lamports);
            }
        } else {
            // Ensure the executing account doesn't have less lamports than before
            require_gte!(
                current_lamports,
                self.executing_account.lamports,
                SmartAccountError::ProgramInteractionModifiedIllegalBalance
            );
        }

        // Check all of the token accounts
        for tracked_token_account in &self.token_accounts {
            // Ensure that any tracked token account is not closed
            if tracked_token_account.account.data_is_empty() {
                return Err(
                    SmartAccountError::ProgramInteractionIllegalTokenAccountModification.into(),
                );
            }
            // Re-deserialize the token account
            let post_token_account =
                InterfaceAccount::<TokenAccount>::try_from(tracked_token_account.account).unwrap();

            // Find the spending limit for the token account if it exists and is active
            if let Some(spending_limit) = spending_limits.iter_mut().find(|spending_limit| {
                spending_limit.mint() == post_token_account.mint
                    && spending_limit.is_active(current_timestamp).is_ok()
            }) {
                {
                    // Saturating subtraction since remaining_amount could be
                    // higher than the balance
                    let minimum_balance = tracked_token_account
                        .balance
                        .saturating_sub(spending_limit.remaining_in_period());

                    // Ensure the token account has no greater difference than the allowed change
                    require_gte!(
                        post_token_account.amount,
                        minimum_balance,
                        SmartAccountError::ProgramInteractionInsufficientTokenAllowance
                    );

                    // If the token account has a lower balance than before, decrement the spending limit
                    if post_token_account.amount < tracked_token_account.balance {
                        spending_limit
                            .decrement(tracked_token_account.balance - post_token_account.amount);
                    }
                }
            } else {
                // Ensure the token account has the exact or greater balance
                // than before
                require_gte!(
                    post_token_account.amount,
                    tracked_token_account.balance,
                    SmartAccountError::ProgramInteractionModifiedIllegalBalance
                );
            }

            // Ensure the delegate, and authority have not changed. Delegated
            // amount may decrease
            let post_delegate: Option<(Pubkey, u64)> =
                if let Some(delegate_key) = Option::from(post_token_account.delegate) {
                    Some((delegate_key, post_token_account.delegated_amount))
                } else {
                    None
                };
            match (post_delegate, tracked_token_account.delegate) {
                (Some(post_delegate), Some(tracked_delegate)) => {
                    require_eq!(post_delegate.0, tracked_delegate.0);
                    require_gte!(post_delegate.1, tracked_delegate.1);
                }
                (None, None) => {}
                _ => {
                    return Err(SmartAccountError::ProgramInteractionIllegalTokenAccountModification.into());
                }
            };
            require_eq!(
                post_token_account.owner,
                tracked_token_account.authority,
                SmartAccountError::ProgramInteractionIllegalTokenAccountModification
            );
        }
        Ok(())
    }
}

// =============================================================================
// AUDIT REPRODUCER — inverted delegated-amount guard (this file, ~line 180)
// =============================================================================
//
//   match (post_delegate, tracked_token_account.delegate) {
//       (Some(post_delegate), Some(tracked_delegate)) => {
//           require_eq!(post_delegate.0, tracked_delegate.0);
//           require_gte!(post_delegate.1, tracked_delegate.1);  // <-- post >= pre  (INVERTED)
//       }
//
// The comment two lines above says "Delegated amount may decrease", but
// `require_gte!(post, pre)` asserts post >= pre — it PERMITS the delegation to
// GROW and REJECTS shrinking. A ProgramInteraction policy with a spending limit
// can therefore run an inner SPL `approve` that raises `delegated_amount` on a
// smart-account-owned token account that already has a delegate, without it
// counting against the limit (token `amount` is unchanged, so the balance check
// passes). The delegate can then move those tokens in a later tx, bypassing the
// policy's per-period cap.
//
// The fix is to swap the operands:
//     require_gte!(tracked_delegate.1, post_delegate.1);  // pre >= post (may only shrink)
//
// These tests exercise the REAL `Balances::evaluate_balance_changes`. Their
// assertions encode the CORRECT behaviour, so on the current (vulnerable) tree
// they FAIL — that failure is the reproduction. After the one-line fix they pass
// and become a regression guard.
//
//   cargo test -p squads-smart-account-program inverted_delegation
#[cfg(test)]
mod inverted_delegation_repro {
    use super::*;
    use crate::state::policies::utils::spending_limit_v2::{
        PeriodV2, QuantityConstraints, TimeConstraints, UsageState,
    };
    use anchor_lang::solana_program::{
        program_option::COption,
        program_pack::Pack,
        program_stubs::{set_syscall_stubs, SyscallStubs},
    };
    use anchor_spl::token::spl_token::{
        self,
        state::{Account as SplTokenAccount, AccountState},
    };
    use std::sync::Once;

    // `Clock::get()` hits a syscall that is unsupported off-chain; stub a fixed time.
    struct FixedClock;
    impl SyscallStubs for FixedClock {
        fn sol_get_clock_sysvar(&self, var_addr: *mut u8) -> u64 {
            let clock = Clock {
                slot: 1,
                epoch_start_timestamp: 0,
                epoch: 0,
                leader_schedule_epoch: 0,
                unix_timestamp: 1_700_000_000,
            };
            unsafe {
                *(var_addr as *mut Clock) = clock;
            }
            0 // SUCCESS
        }
    }

    static CLOCK_STUB: Once = Once::new();
    fn ensure_clock() {
        CLOCK_STUB.call_once(|| {
            set_syscall_stubs(Box::new(FixedClock));
        });
    }

    fn packed_token_account(
        mint: Pubkey,
        owner: Pubkey,
        amount: u64,
        delegate: Pubkey,
        delegated_amount: u64,
    ) -> Vec<u8> {
        let mut acct = SplTokenAccount::default();
        acct.mint = mint;
        acct.owner = owner;
        acct.amount = amount;
        acct.state = AccountState::Initialized;
        acct.delegate = COption::Some(delegate);
        acct.delegated_amount = delegated_amount;
        let mut data = vec![0u8; SplTokenAccount::LEN];
        acct.pack_into_slice(&mut data);
        data
    }

    /// Drives the real `evaluate_balance_changes` for a tracked token account whose
    /// delegation goes `pre_delegated -> post_delegated` (balance unchanged) under an
    /// active spending limit on the mint. Returns the actual result.
    fn run_case(pre_delegated: u64, post_delegated: u64) -> Result<()> {
        ensure_clock();

        let mint = Pubkey::new_unique();
        let smart_account = Pubkey::new_unique(); // executing PDA == token-account owner
        let delegate = Pubkey::new_unique();
        let token_program = spl_token::ID;
        let system = anchor_lang::solana_program::system_program::ID;

        // Executing (smart-account) account: lamports unchanged, so the SOL check passes.
        let exec_key = smart_account;
        let mut exec_lamports = 1_000_000_000u64;
        let mut exec_data: Vec<u8> = Vec::new();
        let exec_info = AccountInfo::new(
            &exec_key,
            false,
            false,
            &mut exec_lamports,
            exec_data.as_mut_slice(),
            &system,
            false,
            0,
        );

        // Token account holds the POST-execution state (delegated_amount = post_delegated).
        let tok_key = Pubkey::new_unique();
        let mut tok_lamports = 2_039_280u64;
        let mut tok_data = packed_token_account(mint, smart_account, 1_000, delegate, post_delegated);
        let tok_info = AccountInfo::new(
            &tok_key,
            false,
            true,
            &mut tok_lamports,
            tok_data.as_mut_slice(),
            &token_program,
            false,
            0,
        );

        // PRE-execution snapshot: same balance, delegation = (delegate, pre_delegated).
        let balances = Balances {
            executing_account: TrackedExecutingAccount {
                account: &exec_info,
                lamports: 1_000_000_000,
            },
            token_accounts: vec![TrackedTokenAccount {
                account: &tok_info,
                balance: 1_000,
                delegate: Some((delegate, pre_delegated)),
                authority: smart_account,
            }],
        };

        // Active spending limit on the mint -> the (Some, Some) delegation branch runs.
        let mut spending_limits = vec![SpendingLimitV2 {
            mint,
            time_constraints: TimeConstraints {
                start: 0,
                expiration: None,
                period: PeriodV2::Monthly,
                accumulate_unused: false,
            },
            quantity_constraints: QuantityConstraints {
                max_per_period: 1_000_000,
                max_per_use: 0,
                enforce_exact_quantity: false,
            },
            usage: UsageState {
                remaining_in_period: 1_000_000,
                last_reset: 0,
            },
        }];

        balances.evaluate_balance_changes(&mut spending_limits)
    }

    /// An inner SPL `approve` raises the delegation 100 -> 1_000_000, far beyond the
    /// spending limit. Token `amount` is untouched, so balance tracking sees nothing.
    /// CORRECT behaviour: reject (the delegation grew). On the vulnerable tree the
    /// inverted guard ACCEPTS it, so this assert fails == bug reproduced.
    #[test]
    fn inverted_delegation_increase_must_be_rejected() {
        let res = run_case(100, 1_000_000);
        assert!(
            res.is_err(),
            "VULNERABILITY REPRODUCED: delegated_amount was raised 100 -> 1_000_000 \
             (a spend-equivalent beyond the spending limit) and evaluate_balance_changes \
             returned {res:?} instead of erroring. The ProgramInteraction spending limit \
             is bypassable. Fix: require_gte!(tracked_delegate.1, post_delegate.1)."
        );
    }

    /// Reducing a delegation (100 -> 50) is safe and the in-code comment says it is
    /// allowed. CORRECT behaviour: accept. On the vulnerable tree the inverted guard
    /// REJECTS it, so this assert fails == inversion reproduced from the other side.
    #[test]
    fn inverted_delegation_decrease_must_be_allowed() {
        let res = run_case(100, 50);
        assert!(
            res.is_ok(),
            "INVERSION REPRODUCED: a safe delegation DECREASE 100 -> 50 was rejected \
             ({res:?}). The code comment says decreases are allowed; the guard is inverted."
        );
    }
}

// =============================================================================
// Class D — spending-limit conservation (delegation). IMPL-TARGETED KANI.
//
// Symbolic generalization of the `#[cfg(test)]` reproducer above: for ANY
// delegation increase (delta > 0) with token balance unchanged, the REAL
// `Balances::evaluate_balance_changes` must debit the increase from
// `remaining_in_period`. The inverted guard at ~line 180
// (`require_gte!(post_delegate.1, tracked_delegate.1)`) lets the increase pass
// undebited, so Kani refutes the conservation assert — counterexample: any
// delta > 0.
//
// Run:  cargo kani -Z stubbing --harness \
//         state::policies::utils::account_tracking::d_kani::delegation_increase_must_be_debited \
//         --no-default-features --features no-entrypoint
//
// Reuses the proven `SplTokenAccount` + `Pack` construction; Clock is supplied
// via `#[kani::stub]` (the cfg(test) path uses runtime `set_syscall_stubs`).
// =============================================================================
#[cfg(kani)]
mod d_kani {
    use super::{Balances, TrackedExecutingAccount, TrackedTokenAccount};
    use crate::state::policies::utils::spending_limit_v2::{
        PeriodV2, QuantityConstraints, SpendingLimitV2, TimeConstraints, UsageState,
    };
    use anchor_lang::prelude::*;
    use anchor_lang::solana_program::program_error::ProgramError;
    use anchor_lang::solana_program::program_option::COption;
    use anchor_lang::solana_program::program_pack::Pack;
    use anchor_lang::solana_program::sysvar::Sysvar;
    use anchor_spl::token::spl_token::{
        self,
        state::{Account as SplTokenAccount, AccountState},
    };

    fn stub_clock_get() -> core::result::Result<Clock, ProgramError> {
        Ok(Clock {
            slot: 1,
            epoch_start_timestamp: 0,
            epoch: 0,
            leader_schedule_epoch: 0,
            unix_timestamp: 1_700_000_000,
        })
    }

    fn packed_token_account(
        mint: Pubkey,
        owner: Pubkey,
        amount: u64,
        delegate: Pubkey,
        delegated_amount: u64,
    ) -> Vec<u8> {
        let mut acct = SplTokenAccount::default();
        acct.mint = mint;
        acct.owner = owner;
        acct.amount = amount;
        acct.state = AccountState::Initialized;
        acct.delegate = COption::Some(delegate);
        acct.delegated_amount = delegated_amount;
        let mut data = vec![0u8; SplTokenAccount::LEN];
        acct.pack_into_slice(&mut data);
        data
    }

    #[kani::proof]
    #[kani::unwind(40)]
    #[kani::stub(anchor_lang::solana_program::clock::Clock::get, stub_clock_get)]
    fn delegation_increase_must_be_debited() {
        let delta: u64 = kani::any();
        kani::assume(delta > 0); // delegate granted more allowance
        let pre_delegated: u64 = 0;
        let post_delegated: u64 = delta;

        let mint = Pubkey::new_from_array([1u8; 32]);
        let smart_account = Pubkey::new_from_array([2u8; 32]); // exec PDA == token owner
        let delegate = Pubkey::new_from_array([3u8; 32]);
        let token_program = spl_token::ID;
        let system = anchor_lang::solana_program::system_program::ID;

        // Executing (vault) account — lamports unchanged, so the SOL check passes.
        let exec_key = smart_account;
        let mut exec_lamports = 1_000_000_000u64;
        let mut exec_data: Vec<u8> = Vec::new();
        let exec_info = AccountInfo::new(
            &exec_key, false, false, &mut exec_lamports, exec_data.as_mut_slice(), &system,
            false, 0,
        );

        // Token account — POST state: balance unchanged, delegated_amount grew.
        let tok_key = Pubkey::new_from_array([9u8; 32]);
        let mut tok_lamports = 2_039_280u64;
        let mut tok_data = packed_token_account(mint, smart_account, 1_000, delegate, post_delegated);
        let tok_info = AccountInfo::new(
            &tok_key, false, true, &mut tok_lamports, tok_data.as_mut_slice(), &token_program,
            false, 0,
        );

        let balances = Balances {
            executing_account: TrackedExecutingAccount {
                account: &exec_info,
                lamports: 1_000_000_000,
            },
            token_accounts: vec![TrackedTokenAccount {
                account: &tok_info,
                balance: 1_000, // pre balance == post balance (no direct spend)
                delegate: Some((delegate, pre_delegated)),
                authority: smart_account,
            }],
        };

        let mut limits = vec![SpendingLimitV2 {
            mint,
            time_constraints: TimeConstraints {
                start: 0,
                expiration: None,
                period: PeriodV2::Monthly,
                accumulate_unused: false,
            },
            quantity_constraints: QuantityConstraints {
                max_per_period: 1_000_000,
                max_per_use: 0,
                enforce_exact_quantity: false,
            },
            usage: UsageState {
                remaining_in_period: 1_000_000,
                last_reset: 0,
            },
        }];

        let before = limits[0].remaining_in_period();
        let result = balances.evaluate_balance_changes(&mut limits);

        if result.is_ok() {
            let after = limits[0].remaining_in_period();
            let debited = before - after; // remaining only ever decreases
            let delegation_increase = post_delegated - pre_delegated; // == delta
            assert!(
                delegation_increase <= debited,
                "delegation increase not debited from remaining_in_period (conservation violated)"
            );
        }
    }
}
