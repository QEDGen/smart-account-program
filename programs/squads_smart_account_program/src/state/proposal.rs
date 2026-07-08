#![allow(deprecated)]
use anchor_lang::prelude::*;

use crate::consensus_trait::ConsensusAccountType;
use crate::errors::*;
use crate::id;
use crate::utils;
use crate::utils::realloc;
use crate::LogAuthorityInfo;
use crate::ProposalEvent;
use crate::ProposalEventType;
use crate::SmartAccountEvent;

/// Stores the data required for tracking the status of a smart account proposal.
/// Each `Proposal` has a 1:1 association with a transaction account, e.g. a `Transaction` or a `SettingsTransaction`;
/// the latter can be executed only after the `Proposal` has been approved and its time lock is released.
#[account]
pub struct Proposal {
    /// The consensus account (settings or policy) this belongs to.
    pub settings: Pubkey,
    /// Index of the smart account transaction this proposal is associated with.
    pub transaction_index: u64,
    /// The rent collector for the proposal account.
    pub rent_collector: Pubkey,
    /// The status of the transaction.
    pub status: ProposalStatus,
    /// PDA bump.
    pub bump: u8,
    /// Keys that have approved/signed.
    pub approved: Vec<Pubkey>,
    /// Keys that have rejected.
    pub rejected: Vec<Pubkey>,
    /// Keys that have cancelled (Approved only).
    pub cancelled: Vec<Pubkey>,
}

impl Proposal {
    pub fn size(signers_len: usize) -> usize {
        8 +   // anchor account discriminator
        32 +  // settings
        8 +   // index
        32 +  // rent_payer
        1 +   // status enum variant
        8 +   // status enum wrapped timestamp (i64)
        1 +   // bump
        (4 + (signers_len * 32)) + // approved vec
        (4 + (signers_len * 32)) + // rejected vec
        (4 + (signers_len * 32)) // cancelled vec
    }

    /// Register an approval vote.
    pub fn approve(&mut self, signer: Pubkey, threshold: usize) -> Result<()> {
        // If `signer` has previously voted to reject, remove that vote.
        if let Some(vote_index) = self.has_voted_reject(signer.key()) {
            self.remove_rejection_vote(vote_index);
        }

        // Insert the vote of approval.
        match self.approved.binary_search(&signer) {
            Ok(_) => return err!(SmartAccountError::AlreadyApproved),
            Err(pos) => self.approved.insert(pos, signer),
        };

        // If current number of approvals reaches threshold, mark the transaction as `Approved`.
        if self.approved.len() >= threshold {
            self.status = ProposalStatus::Approved {
                timestamp: Clock::get()?.unix_timestamp,
            };
        }

        Ok(())
    }

    /// Register a rejection vote.
    pub fn reject(&mut self, signer: Pubkey, cutoff: usize) -> Result<()> {
        // If `signer` has previously voted to approve, remove that vote.
        if let Some(vote_index) = self.has_voted_approve(signer.key()) {
            self.remove_approval_vote(vote_index);
        }

        // Insert the vote of rejection.
        match self.rejected.binary_search(&signer) {
            Ok(_) => return err!(SmartAccountError::AlreadyRejected),
            Err(pos) => self.rejected.insert(pos, signer),
        };

        // If current number of rejections reaches cutoff, mark the transaction as `Rejected`.
        if self.rejected.len() >= cutoff {
            self.status = ProposalStatus::Rejected {
                timestamp: Clock::get()?.unix_timestamp,
            };
        }

        Ok(())
    }

    /// Registers a cancellation vote.
    pub fn cancel(&mut self, signer: Pubkey, threshold: usize) -> Result<()> {
        // Insert the vote of cancellation.
        match self.cancelled.binary_search(&signer) {
            Ok(_) => return err!(SmartAccountError::AlreadyCancelled),
            Err(pos) => self.cancelled.insert(pos, signer),
        };

        // If current number of cancellations reaches threshold, mark the transaction as `Cancelled`.
        if self.cancelled.len() >= threshold {
            self.status = ProposalStatus::Cancelled {
                timestamp: Clock::get()?.unix_timestamp,
            };
        }

        Ok(())
    }

    /// Check if the signer approved the transaction.
    /// Returns `Some(index)` if `signer` has approved the transaction, with `index` into the `approved` vec.
    fn has_voted_approve(&self, signer: Pubkey) -> Option<usize> {
        self.approved.binary_search(&signer).ok()
    }

    /// Check if the signer rejected the transaction.
    /// Returns `Some(index)` if `signer` has rejected the transaction, with `index` into the `rejected` vec.
    fn has_voted_reject(&self, signer: Pubkey) -> Option<usize> {
        self.rejected.binary_search(&signer).ok()
    }

    /// Delete the vote of rejection at the `index`.
    fn remove_rejection_vote(&mut self, index: usize) {
        self.rejected.remove(index);
    }

    /// Delete the vote of approval at the `index`.
    fn remove_approval_vote(&mut self, index: usize) {
        self.approved.remove(index);
    }

    /// Check if the proposal account space needs to be reallocated to accommodate `cancelled` vec.
    /// Proposal size is crated at creation, and thus may not accomodate enough space for all signers to cancel if more are added or changed
    /// Returns `true` if the account was reallocated.
    pub fn realloc_if_needed<'a>(
        proposal: AccountInfo<'a>,
        signers_length: usize,
        rent_payer: Option<AccountInfo<'a>>,
        system_program: Option<AccountInfo<'a>>,
    ) -> Result<bool> {
        // Sanity checks
        require_keys_eq!(
            *proposal.owner,
            id(),
            SmartAccountError::IllegalAccountOwner
        );

        let current_account_size = proposal.data.borrow().len();
        let account_size_to_fit_signers = Proposal::size(signers_length);

        // Check if we need to reallocate space.
        if current_account_size >= account_size_to_fit_signers {
            return Ok(false);
        }
        // Reallocate more space.
        realloc(&proposal, account_size_to_fit_signers, rent_payer, system_program)?;

        Ok(true)
    }

    /// Close the proposal account if it exists, transferring rent to the rent collector
    pub fn close_if_exists<'info>(
        proposal_account: Option<Proposal>,
        proposal_info: AccountInfo<'info>,
        proposal_rent_collector: AccountInfo<'info>,
        log_authority_info: &LogAuthorityInfo<'info>,
        consensus_account_type: ConsensusAccountType,
    ) -> Result<()> {
        if let Some(proposal) = proposal_account {
            require!(
                proposal_rent_collector.key() == proposal.rent_collector,
                SmartAccountError::InvalidRentCollector
            );
            let proposal_key = proposal_info.key();
            utils::close(
                proposal_info,
                proposal_rent_collector,
            )?;
            let event = ProposalEvent {
                event_type: ProposalEventType::Close,
                consensus_account: log_authority_info.authority.key(),
                consensus_account_type,
                proposal_pubkey: proposal_key,
                transaction_index: proposal.transaction_index,
                signer: None,
                memo: None,
                proposal: None,
            };
            SmartAccountEvent::ProposalEvent(event).log(&log_authority_info)?;
        }
        Ok(())
    }
}

/// The status of a proposal.
/// Each variant wraps a timestamp of when the status was set.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum ProposalStatus {
    /// Proposal is in the draft mode and can be voted on.
    Draft { timestamp: i64 },
    /// Proposal is live and ready for voting.
    Active { timestamp: i64 },
    /// Proposal has been rejected.
    Rejected { timestamp: i64 },
    /// Proposal has been approved and is pending execution.
    Approved { timestamp: i64 },
    /// Proposal is being executed. This is a transient state that always transitions to `Executed` in the span of a single transaction.
    #[deprecated(
        note = "This status used to be used to prevent reentrancy attacks. It is no longer needed."
    )]
    Executing,
    /// Proposal has been executed.
    Executed { timestamp: i64 },
    /// Proposal has been cancelled.
    Cancelled { timestamp: i64 },
}

// =============================================================================
// AUDIT REPRODUCER — `cancel_proposal` minority veto of an Approved transaction
// =============================================================================
// `Proposal::cancel` (above) flips status to `Cancelled` once `cancelled.len() >=
// threshold`, and never checks that a canceller previously approved. The
// instruction guard (`proposal_vote.rs::validate`, Vote arm) only requires
// status == Approved + `Permission::Vote` — NOT prior approval. So a
// threshold-sized faction that did not approve (or actively rejected) can veto a
// quorum-approved transaction before it executes.
//
// Maps to SECURITY.md "Loss of Availability / freeze a user's ability to claim
// funds" in spirit (liveness/griefing — no theft). May be intentional (close to
// the documented Squads cancel model); this reproduces the mechanism so intent
// can be confirmed / pinned as an invariant.
//
//   cargo test -p squads-smart-account-program cancel_minority_veto
#[cfg(test)]
mod cancel_minority_veto_repro {
    use super::*;
    use anchor_lang::solana_program::program_stubs::{set_syscall_stubs, SyscallStubs};
    use std::sync::Once;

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
            0
        }
    }
    static CLOCK_STUB: Once = Once::new();
    fn ensure_clock() {
        CLOCK_STUB.call_once(|| {
            set_syscall_stubs(Box::new(FixedClock));
        });
    }

    #[test]
    fn cancel_minority_veto_non_approvers_can_cancel_approved() {
        ensure_clock();
        let threshold = 2usize;

        // A proposal the multisig has APPROVED (approvers a1, a2 reached threshold).
        let a1 = Pubkey::new_unique();
        let a2 = Pubkey::new_unique();
        let mut proposal = Proposal {
            settings: Pubkey::new_unique(),
            transaction_index: 1,
            rent_collector: Pubkey::new_unique(),
            status: ProposalStatus::Approved {
                timestamp: 1_699_000_000,
            },
            bump: 255,
            approved: vec![a1, a2],
            rejected: vec![],
            cancelled: vec![],
        };

        // A DIFFERENT faction (neither of whom approved) cancels it.
        let c1 = Pubkey::new_unique();
        let c2 = Pubkey::new_unique();
        assert!(!proposal.approved.contains(&c1) && !proposal.approved.contains(&c2));

        proposal.cancel(c1, threshold).unwrap();
        proposal.cancel(c2, threshold).unwrap();

        assert!(
            matches!(proposal.status, ProposalStatus::Cancelled { .. }),
            "REPRODUCED: a threshold-sized faction of NON-approvers cancelled a \
             quorum-approved transaction. `Proposal::cancel` never checks that a \
             canceller previously approved."
        );
    }
}

// =============================================================================
// A4 — approve threshold soundness (Kani). `Proposal::approve` sets status to
// `Approved` only when `approved.len() >= threshold`. Verifies the REAL
// `Proposal::approve` against a symbolic proposal: post-approve,
// status == Approved  ⟹  approved.len() >= threshold. Preserve property
// (reconfirms Certora P-10 `invariant_proposal_active`) — expected GREEN.
//
//   cargo kani -Z stubbing --harness \
//     state::proposal::approve_kani::approve_sets_approved_only_at_threshold \
//     --no-default-features --features no-entrypoint
// =============================================================================
#[cfg(kani)]
mod approve_kani {
    use super::*;
    use anchor_lang::solana_program::program_error::ProgramError;
    #[allow(unused_imports)]
    use anchor_lang::solana_program::sysvar::Sysvar;

    fn stub_clock_get() -> core::result::Result<Clock, ProgramError> {
        Ok(Clock {
            slot: 1,
            epoch_start_timestamp: 0,
            epoch: 0,
            leader_schedule_epoch: 0,
            unix_timestamp: 1_700_000_000,
        })
    }

    #[kani::proof]
    #[kani::unwind(40)]
    #[kani::stub(anchor_lang::solana_program::clock::Clock::get, stub_clock_get)]
    fn approve_sets_approved_only_at_threshold() {
        // Symbolic prior-approval count over sorted distinct keys, + threshold.
        let n: usize = kani::any();
        kani::assume(n <= 3);
        let keys = [
            Pubkey::new_from_array([1u8; 32]),
            Pubkey::new_from_array([2u8; 32]),
            Pubkey::new_from_array([3u8; 32]),
        ];
        let mut approved = Vec::with_capacity(3);
        let mut i = 0;
        while i < n {
            approved.push(keys[i]);
            i += 1;
        }
        let threshold: usize = kani::any();
        kani::assume(threshold >= 1 && threshold <= 4);

        // A signer NOT already approved (distinct, sorts last) → it inserts.
        let signer = Pubkey::new_from_array([9u8; 32]);

        let mut p = Proposal {
            settings: Pubkey::new_from_array([0u8; 32]),
            transaction_index: 0,
            rent_collector: Pubkey::new_from_array([0u8; 32]),
            status: ProposalStatus::Active { timestamp: 0 }, // not yet Approved
            bump: 0,
            approved,
            rejected: Vec::new(),
            cancelled: Vec::new(),
        };

        let res = p.approve(signer, threshold);
        if res.is_ok() {
            // Threshold soundness: status flips to Approved ONLY when the
            // approval count actually reached the threshold.
            if matches!(p.status, ProposalStatus::Approved { .. }) {
                assert!(
                    p.approved.len() >= threshold,
                    "status == Approved implies approved.len() >= threshold"
                );
            }
        }
    }
}

// =============================================================================
// Consensus voting-registration core (Kani). Reconfirms Certora P-10
// (invariant_proposal_active / _rejected) over the REAL `Proposal` methods:
// reject/cancel are threshold-sound, and voting is dedup'd + exclusive.
// Expected GREEN.
//
//   cargo kani -Z stubbing --no-default-features --features no-entrypoint \
//     --harness reject_sets_rejected_only_at_cutoff \
//     --harness cancel_sets_cancelled_only_at_threshold \
//     --harness approve_rejects_duplicate \
//     --harness approve_clears_prior_rejection
// =============================================================================
#[cfg(kani)]
mod proposal_consensus_kani {
    use super::*;
    use anchor_lang::solana_program::program_error::ProgramError;
    #[allow(unused_imports)]
    use anchor_lang::solana_program::sysvar::Sysvar;

    fn stub_clock_get() -> core::result::Result<Clock, ProgramError> {
        Ok(Clock {
            slot: 1,
            epoch_start_timestamp: 0,
            epoch: 0,
            leader_schedule_epoch: 0,
            unix_timestamp: 1_700_000_000,
        })
    }

    fn base_proposal(
        status: ProposalStatus,
        approved: Vec<Pubkey>,
        rejected: Vec<Pubkey>,
        cancelled: Vec<Pubkey>,
    ) -> Proposal {
        Proposal {
            settings: Pubkey::new_from_array([0u8; 32]),
            transaction_index: 0,
            rent_collector: Pubkey::new_from_array([0u8; 32]),
            status,
            bump: 0,
            approved,
            rejected,
            cancelled,
        }
    }

    /// A sorted, distinct prefix of length `n` (≤ 3) — a valid `binary_search`
    /// input, so a distinct `[9; 32]` signer sorts last and inserts.
    fn sorted_prefix(n: usize) -> Vec<Pubkey> {
        let keys = [
            Pubkey::new_from_array([1u8; 32]),
            Pubkey::new_from_array([2u8; 32]),
            Pubkey::new_from_array([3u8; 32]),
        ];
        let mut v = Vec::with_capacity(3);
        let mut i = 0;
        while i < n {
            v.push(keys[i]);
            i += 1;
        }
        v
    }

    /// Reject soundness: status flips to `Rejected` only at the cutoff.
    #[kani::proof]
    #[kani::unwind(40)]
    #[kani::stub(anchor_lang::solana_program::clock::Clock::get, stub_clock_get)]
    fn reject_sets_rejected_only_at_cutoff() {
        let n: usize = kani::any();
        kani::assume(n <= 3);
        let cutoff: usize = kani::any();
        kani::assume(cutoff >= 1 && cutoff <= 4);
        let signer = Pubkey::new_from_array([9u8; 32]);
        let mut p = base_proposal(
            ProposalStatus::Active { timestamp: 0 },
            Vec::new(),
            sorted_prefix(n),
            Vec::new(),
        );
        let res = p.reject(signer, cutoff);
        if res.is_ok() && matches!(p.status, ProposalStatus::Rejected { .. }) {
            assert!(
                p.rejected.len() >= cutoff,
                "status == Rejected implies rejected.len() >= cutoff"
            );
        }
    }

    /// Cancel soundness: status flips to `Cancelled` only at the threshold.
    #[kani::proof]
    #[kani::unwind(40)]
    #[kani::stub(anchor_lang::solana_program::clock::Clock::get, stub_clock_get)]
    fn cancel_sets_cancelled_only_at_threshold() {
        let n: usize = kani::any();
        kani::assume(n <= 3);
        let threshold: usize = kani::any();
        kani::assume(threshold >= 1 && threshold <= 4);
        let signer = Pubkey::new_from_array([9u8; 32]);
        let mut p = base_proposal(
            ProposalStatus::Approved { timestamp: 0 },
            Vec::new(),
            Vec::new(),
            sorted_prefix(n),
        );
        let res = p.cancel(signer, threshold);
        if res.is_ok() && matches!(p.status, ProposalStatus::Cancelled { .. }) {
            assert!(
                p.cancelled.len() >= threshold,
                "status == Cancelled implies cancelled.len() >= threshold"
            );
        }
    }

    /// A5a — no double approval: re-approving an already-approved signer errors
    /// and leaves the approved set unchanged.
    #[kani::proof]
    #[kani::unwind(40)]
    #[kani::stub(anchor_lang::solana_program::clock::Clock::get, stub_clock_get)]
    fn approve_rejects_duplicate() {
        let signer = Pubkey::new_from_array([2u8; 32]);
        // `signer` is already present (sorted: [1] < [2]).
        let approved = vec![Pubkey::new_from_array([1u8; 32]), signer];
        let mut p = base_proposal(
            ProposalStatus::Active { timestamp: 0 },
            approved,
            Vec::new(),
            Vec::new(),
        );
        let before = p.approved.len();
        let res = p.approve(signer, 99);
        assert!(res.is_err(), "re-approving an already-approved signer must error");
        assert!(
            p.approved.len() == before,
            "a rejected duplicate must not change the approved set"
        );
    }

    /// A5b — vote exclusivity: approving clears a prior rejection (a signer is
    /// never counted in both `approved` and `rejected`).
    #[kani::proof]
    #[kani::unwind(40)]
    #[kani::stub(anchor_lang::solana_program::clock::Clock::get, stub_clock_get)]
    fn approve_clears_prior_rejection() {
        let signer = Pubkey::new_from_array([9u8; 32]);
        let mut p = base_proposal(
            ProposalStatus::Active { timestamp: 0 },
            Vec::new(),
            vec![signer],
            Vec::new(),
        );
        // High threshold so the status doesn't flip — isolate the exclusivity effect.
        let res = p.approve(signer, 99);
        if res.is_ok() {
            assert!(p.approved.contains(&signer), "approve records the approval");
            assert!(
                !p.rejected.contains(&signer),
                "approve clears the prior rejection (no double-vote)"
            );
        }
    }
}
