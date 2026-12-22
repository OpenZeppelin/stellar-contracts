extern crate std;

use soroban_sdk::{
    contract,
    testutils::{Address as _, Ledger as _},
    vec, Address, Env, Vec,
};

use crate::rwa::compliance::{
    modules::initial_lockup_period::{
        storage::{
            debit_forced, get_locked_amount, get_locked_details, get_lockup_period,
            is_preset_completed, mark_preset_completed, migrate_locks, on_created, on_destroyed,
            on_transfer, preset_locks, set_lockup_period, LockedTokens,
        },
        MAX_LOCKS,
    },
    TransferKind,
};

#[contract]
struct TestInitialLockupPeriodContract;

#[test]
fn set_lockup_period_persists_value() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);

    e.as_contract(&module_id, || {
        assert_eq!(get_lockup_period(&e, &token), 0);

        set_lockup_period(&e, &token, 17_280);
        assert_eq!(get_lockup_period(&e, &token), 17_280);
    });
}

#[test]
fn on_created_locks_minted_tokens() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 80, &token);

        let details = get_locked_details(&e, &token, &wallet);
        assert_eq!(details.total_locked, 80);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 80, release_ledger: 100 }]);
        assert_eq!(get_locked_amount(&e, &token, &wallet), 80);
    });
}

#[test]
fn on_created_without_period_creates_no_lock() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        on_created(&e, &wallet, 80, &token);

        let details = get_locked_details(&e, &token, &wallet);
        assert_eq!(details.total_locked, 0);
        assert_eq!(details.locks.len(), 0);
        assert_eq!(get_locked_amount(&e, &token, &wallet), 0);
    });
}

#[test]
fn on_created_zero_amount_creates_no_lock() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 0, &token);

        assert_eq!(get_locked_details(&e, &token, &wallet).locks.len(), 0);
        assert_eq!(get_locked_amount(&e, &token, &wallet), 0);
    });
}

#[test]
fn on_created_prunes_expired_locks() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 50, &token); // releases at t=100

        // The first lock has expired by the second mint: instead of letting
        // the entry grow, the mint drops it while appending the new lock.
        e.ledger().with_mut(|li| li.sequence_number = 100);
        on_created(&e, &wallet, 30, &token); // releases at t=200

        let details = get_locked_details(&e, &token, &wallet);
        assert_eq!(details.total_locked, 30);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 30, release_ledger: 200 }]);
        assert_eq!(get_locked_amount(&e, &token, &wallet), 30);
    });
}

#[test]
fn on_created_pruning_keeps_active_locks() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 50, &token); // releases at t=100
        e.ledger().with_mut(|li| li.sequence_number = 50);
        on_created(&e, &wallet, 40, &token); // releases at t=150

        // Only the first lock has expired: the mint prunes it and carries
        // the still-active one over untouched.
        e.ledger().with_mut(|li| li.sequence_number = 120);
        on_created(&e, &wallet, 30, &token); // releases at t=220

        let details = get_locked_details(&e, &token, &wallet);
        assert_eq!(details.total_locked, 70);
        assert_eq!(
            details.locks,
            vec![
                &e,
                LockedTokens { amount: 40, release_ledger: 150 },
                LockedTokens { amount: 30, release_ledger: 220 },
            ]
        );
        assert_eq!(get_locked_amount(&e, &token, &wallet), 70);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #389)")]
fn on_created_panics_at_lock_bound() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        let mut locks = Vec::new(&e);
        for _ in 0..MAX_LOCKS {
            locks.push_back(LockedTokens { amount: 1, release_ledger: 1_000_000 });
        }
        preset_locks(&e, &token, &wallet, &locks);

        // Every seeded lock is still active, so the mint cannot make room
        // by pruning and must reject instead.
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 10, &token);
    });
}

#[test]
fn on_created_at_lock_bound_succeeds_after_pruning() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        // The wallet sits at the bound, but its oldest lock releases at
        // t=10.
        let mut locks = vec![&e, LockedTokens { amount: 1, release_ledger: 10 }];
        for _ in 1..MAX_LOCKS {
            locks.push_back(LockedTokens { amount: 1, release_ledger: 1_000_000 });
        }
        preset_locks(&e, &token, &wallet, &locks);

        // Once that lock expires, the mint prunes it and the append fits
        // within the bound again.
        e.ledger().with_mut(|li| li.sequence_number = 10);
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 10, &token);

        let details = get_locked_details(&e, &token, &wallet);
        assert_eq!(details.locks.len(), MAX_LOCKS);
        assert_eq!(details.total_locked, i128::from(MAX_LOCKS) - 1 + 10);
    });
}

#[test]
fn on_created_prunes_expired_zero_amount_locks() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        // A wallet seeded to the bound with zero-amount locks: nothing to
        // subtract from `total_locked`, but the entries must still be
        // dropped once expired or the wallet could never mint again.
        let mut locks = Vec::new(&e);
        for _ in 0..MAX_LOCKS {
            locks.push_back(LockedTokens { amount: 0, release_ledger: 10 });
        }
        preset_locks(&e, &token, &wallet, &locks);

        e.ledger().with_mut(|li| li.sequence_number = 10);
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 10, &token);

        let details = get_locked_details(&e, &token, &wallet);
        assert_eq!(details.total_locked, 10);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 10, release_ledger: 110 }]);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #389)")]
fn preset_locks_panics_above_lock_bound() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        let mut locks = Vec::new(&e);
        for _ in 0..=MAX_LOCKS {
            locks.push_back(LockedTokens { amount: 1, release_ledger: 1_000_000 });
        }
        preset_locks(&e, &token, &wallet, &locks);
    });
}

#[test]
fn on_transfer_allows_free_portion_only() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // 100 of the wallet's 150 stay locked until t=1000.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        // Spending the free portion succeeds and leaves the lock untouched.
        on_transfer(&e, &from, &to, 150, 50, &TransferKind::Standard, &token);
        assert_eq!(get_locked_details(&e, &token, &from).total_locked, 100);
    });
}

#[test]
fn on_transfer_without_locks_succeeds() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // No lockup period configured, so the mint creates no lock.
        on_created(&e, &from, 80, &token);

        on_transfer(&e, &from, &to, 80, 30, &TransferKind::Standard, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 0);
        assert_eq!(details.locks.len(), 0);
    });
}

#[test]
fn on_transfer_consumes_expired_locks() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 100, &token);

        e.ledger().with_mut(|li| li.sequence_number = 100);
        // Sender holds 100 going into the transfer.
        on_transfer(&e, &from, &to, 100, 60, &TransferKind::Standard, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 40);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 40, release_ledger: 100 }]);
    });
}

#[test]
fn on_transfer_consumes_locks_oldest_first() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 50, &token); // releases at t=100
        e.ledger().with_mut(|li| li.sequence_number = 10);
        on_created(&e, &from, 50, &token); // releases at t=110

        e.ledger().with_mut(|li| li.sequence_number = 200);
        // Sender holds 100 going into the transfer.
        on_transfer(&e, &from, &to, 100, 70, &TransferKind::Standard, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 30);
        // The first lock is fully consumed; the second keeps its remainder.
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 30, release_ledger: 110 }]);
    });
}

#[test]
fn on_transfer_keeps_unexpired_locks_intact() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 50, &token); // releases at t=100
        e.ledger().with_mut(|li| li.sequence_number = 50);
        on_created(&e, &from, 50, &token); // releases at t=150

        // Only the first lock has expired.
        e.ledger().with_mut(|li| li.sequence_number = 120);
        on_transfer(&e, &from, &to, 100, 50, &TransferKind::Standard, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 50);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 50, release_ledger: 150 }]);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #399)")]
fn on_transfer_panics_when_tokens_still_locked() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 80, &token);

        on_transfer(&e, &from, &to, 80, 1, &TransferKind::Standard, &token);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #399)")]
fn on_transfer_delegated_cannot_spend_locked_tokens() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);
    let spender = Address::generate(&e);

    e.as_contract(&module_id, || {
        // The wallet's entire balance stays locked until t=1000.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 80, release_ledger: 1_000 }],
        );

        // A delegated transfer (approved spender) is not privileged: dipping
        // into the locked region is rejected exactly like a standard one.
        on_transfer(&e, &from, &to, 80, 1, &TransferKind::Delegated(spender), &token);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #399)")]
fn on_transfer_panics_when_balance_insufficient() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // No locks, but the spend exceeds the wallet's balance.
        on_transfer(&e, &from, &to, 5, 10, &TransferKind::Standard, &token);
    });
}

#[test]
fn on_transfer_forced_consumes_active_locks() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 80, &token);

        // Everything is still locked, but a forced transfer (seizure) is not
        // rejected: the moved tokens' locks are consumed.
        on_transfer(&e, &from, &to, 80, 80, &TransferKind::Forced, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 0);
        assert_eq!(details.locks.len(), 0);
    });
}

#[test]
fn on_transfer_forced_uses_free_portion_first() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // 100 of the wallet's 150 stay locked until t=1000.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        // Forcing 70 out: 50 covered by the free portion, 20 consumed from
        // the active lock.
        on_transfer(&e, &from, &to, 150, 70, &TransferKind::Forced, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 80);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 80, release_ledger: 1_000 }]);
    });
}

#[test]
fn debit_forced_consumes_active_locks_in_stored_order() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 1_000);
        on_created(&e, &from, 50, &token); // releases at t=1000
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 50, &token); // releases at t=100

        // Neither lock has released: the first stored one is consumed first,
        // even though it releases later.
        on_transfer(&e, &from, &to, 100, 70, &TransferKind::Forced, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 30);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 30, release_ledger: 100 }]);
    });
}

#[test]
fn debit_forced_takes_expired_locks_before_active_ones() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // Shortening the period between two mints stores the later-releasing
        // lock ahead of the earlier-releasing one.
        set_lockup_period(&e, &token, 1_000);
        on_created(&e, &from, 100, &token); // releases at t=1000
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 100, &token); // releases at t=100

        // Only the second lock has released: 100 of the 200 is spendable, and
        // the seizure takes exactly that part.
        e.ledger().with_mut(|li| li.sequence_number = 200);
        on_transfer(&e, &from, &to, 200, 100, &TransferKind::Forced, &token);

        let active = vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }];
        assert_eq!(get_locked_amount(&e, &token, &from), 100);
        assert_eq!(get_locked_details(&e, &token, &from).locks, active);

        // A further seizure has only the active lock left to consume.
        on_transfer(&e, &from, &to, 100, 30, &TransferKind::Forced, &token);
        assert_eq!(get_locked_amount(&e, &token, &from), 70);
    });
}

#[test]
fn debit_forced_within_free_portion_leaves_locks_untouched() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // A wallet with no locks: the forced debit has nothing to consume.
        on_transfer(&e, &from, &to, 80, 30, &TransferKind::Forced, &token);
        assert_eq!(get_locked_details(&e, &token, &from).locks.len(), 0);

        // 100 of the wallet's 150 stay locked until t=1000; forcing out the
        // free 50 leaves the lock schedule untouched.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );
        on_transfer(&e, &from, &to, 150, 50, &TransferKind::Forced, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 100);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }]);
    });
}

#[test]
fn debit_forced_carries_over_locks_past_the_consumed_amount() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // The wallet's full balance of 100 is locked across two entries.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![
                &e,
                LockedTokens { amount: 40, release_ledger: 500 },
                LockedTokens { amount: 60, release_ledger: 1_000 },
            ],
        );

        // Forcing out exactly the first lock's amount: consumption ends at
        // the lock boundary and the second entry is carried over untouched.
        on_transfer(&e, &from, &to, 100, 40, &TransferKind::Forced, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 60);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 60, release_ledger: 1_000 }]);
    });
}

#[test]
fn debit_forced_tolerates_lock_shortfall() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);

    e.as_contract(&module_id, || {
        // Locks exceed the wallet's actual balance (a wrongly seeded preset):
        // the forced debit consumes what exists and never panics.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        debit_forced(&e, &token, &from, 50, 50);
        assert_eq!(get_locked_details(&e, &token, &from).total_locked, 50);
    });
}

#[test]
fn on_transfer_recovery_migrates_active_locks() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 80, &token);

        // Everything is still locked; a recovery is not rejected and the
        // schedule follows the balance onto the new wallet.
        on_transfer(&e, &from, &to, 80, 80, &TransferKind::Recovery, &token);

        let source = get_locked_details(&e, &token, &from);
        assert_eq!(source.total_locked, 0);
        assert_eq!(source.locks.len(), 0);

        let destination = get_locked_details(&e, &token, &to);
        assert_eq!(destination.total_locked, 80);
        assert_eq!(destination.locks, vec![&e, LockedTokens { amount: 80, release_ledger: 100 }]);
    });
}

#[test]
fn on_transfer_recovery_migrates_only_the_locked_portion() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // 100 of the wallet's 150 stay locked until t=1000; recovering the
        // whole balance moves the lock, and only the lock, to the new wallet.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        on_transfer(&e, &from, &to, 150, 150, &TransferKind::Recovery, &token);

        assert_eq!(get_locked_details(&e, &token, &from).total_locked, 0);

        let destination = get_locked_details(&e, &token, &to);
        assert_eq!(destination.total_locked, 100);
        assert_eq!(
            destination.locks,
            vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }]
        );
    });
}

#[test]
fn on_transfer_recovery_preserves_release_ledgers() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 50, &token); // releases at t=100
        e.ledger().with_mut(|li| li.sequence_number = 10);
        on_created(&e, &from, 50, &token); // releases at t=110

        // Both entries migrate intact, keeping their distinct release times.
        on_transfer(&e, &from, &to, 100, 100, &TransferKind::Recovery, &token);

        let destination = get_locked_details(&e, &token, &to);
        assert_eq!(destination.total_locked, 100);
        assert_eq!(
            destination.locks,
            vec![
                &e,
                LockedTokens { amount: 50, release_ledger: 100 },
                LockedTokens { amount: 50, release_ledger: 110 },
            ]
        );
    });
}

#[test]
fn on_transfer_recovery_partial_amount_splits_lock() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // 100 of the wallet's 150 stay locked until t=1000. Recovering 70:
        // 50 covered by the free portion, 20 split out of the active lock.
        // The consumed piece moves; the remainder stays; both keep the
        // release time.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        on_transfer(&e, &from, &to, 150, 70, &TransferKind::Recovery, &token);

        let source = get_locked_details(&e, &token, &from);
        assert_eq!(source.total_locked, 80);
        assert_eq!(source.locks, vec![&e, LockedTokens { amount: 80, release_ledger: 1_000 }]);

        let destination = get_locked_details(&e, &token, &to);
        assert_eq!(destination.total_locked, 20);
        assert_eq!(destination.locks, vec![&e, LockedTokens { amount: 20, release_ledger: 1_000 }]);
    });
}

#[test]
fn on_transfer_recovery_within_free_portion_leaves_locks_untouched() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // 100 of the wallet's 150 stay locked until t=1000. A partial
        // recovery covered entirely by the free portion dips into no lock:
        // nothing migrates and both schedules stay untouched.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        on_transfer(&e, &from, &to, 150, 50, &TransferKind::Recovery, &token);

        let source = get_locked_details(&e, &token, &from);
        assert_eq!(source.total_locked, 100);
        assert_eq!(source.locks, vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }]);
        assert_eq!(get_locked_details(&e, &token, &to).locks.len(), 0);
    });
}

#[test]
fn on_transfer_recovery_merges_with_destination_locks() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // The destination already carries a lock of its own; the migrated
        // entries are appended and the aggregates add up.
        preset_locks(&e, &token, &to, &vec![&e, LockedTokens { amount: 30, release_ledger: 500 }]);
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        on_transfer(&e, &from, &to, 100, 100, &TransferKind::Recovery, &token);

        let destination = get_locked_details(&e, &token, &to);
        assert_eq!(destination.total_locked, 130);
        assert_eq!(
            destination.locks,
            vec![
                &e,
                LockedTokens { amount: 30, release_ledger: 500 },
                LockedTokens { amount: 100, release_ledger: 1_000 },
            ]
        );
    });
}

#[test]
fn on_transfer_recovery_drops_expired_entries_on_both_wallets() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // Each wallet holds one expired entry (t=100) and one active entry.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![
                &e,
                LockedTokens { amount: 40, release_ledger: 100 },
                LockedTokens { amount: 60, release_ledger: 1_000 },
            ],
        );
        preset_locks(
            &e,
            &token,
            &to,
            &vec![
                &e,
                LockedTokens { amount: 10, release_ledger: 100 },
                LockedTokens { amount: 30, release_ledger: 500 },
            ],
        );
        e.ledger().with_mut(|li| li.sequence_number = 200);

        on_transfer(&e, &from, &to, 100, 100, &TransferKind::Recovery, &token);

        // Only the active entries survive: `to`'s own and the migrated one.
        let destination = get_locked_details(&e, &token, &to);
        assert_eq!(destination.total_locked, 90);
        assert_eq!(
            destination.locks,
            vec![
                &e,
                LockedTokens { amount: 30, release_ledger: 500 },
                LockedTokens { amount: 60, release_ledger: 1_000 },
            ]
        );
        assert_eq!(get_locked_details(&e, &token, &from).total_locked, 0);
    });
}

#[test]
fn on_transfer_recovery_clears_fully_expired_source() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        preset_locks(
            &e,
            &token,
            &from,
            &vec![
                &e,
                LockedTokens { amount: 40, release_ledger: 100 },
                LockedTokens { amount: 60, release_ledger: 150 },
            ],
        );
        e.ledger().with_mut(|li| li.sequence_number = 200);

        // Every lock on the lost wallet has expired: nothing migrates, and
        // the lost wallet's stored entry is written back empty rather than
        // left holding the expired list.
        on_transfer(&e, &from, &to, 100, 100, &TransferKind::Recovery, &token);

        let source = get_locked_details(&e, &token, &from);
        assert_eq!(source.total_locked, 0);
        assert_eq!(source.locks.len(), 0);
        assert_eq!(get_locked_details(&e, &token, &to).locks.len(), 0);
    });
}

#[test]
fn on_transfer_recovery_succeeds_when_full_wallets_have_expired() {
    let e = Env::default();
    e.cost_estimate().budget().reset_unlimited();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    // Both wallets at the cap: 1024 entries merged would not fit in one
    // contract-data entry. Each mint runs as its own invocation, as on-chain.
    // All locks release at t=1000, except the source's last one (t=1500).
    e.as_contract(&module_id, || set_lockup_period(&e, &token, 1_000));
    for _ in 0..MAX_LOCKS {
        e.as_contract(&module_id, || on_created(&e, &to, 1, &token));
    }
    for _ in 0..MAX_LOCKS - 1 {
        e.as_contract(&module_id, || on_created(&e, &from, 1, &token));
    }
    e.ledger().with_mut(|li| li.sequence_number = 500);
    e.as_contract(&module_id, || on_created(&e, &from, 1, &token));

    // Only the single active entry is carried over, so the write fits. The
    // recovery itself runs under the default budget.
    e.ledger().with_mut(|li| li.sequence_number = 1_000);
    e.cost_estimate().budget().reset_default();
    e.as_contract(&module_id, || {
        let balance = MAX_LOCKS as i128;
        on_transfer(&e, &from, &to, balance, balance, &TransferKind::Recovery, &token);

        let destination = get_locked_details(&e, &token, &to);
        assert_eq!(destination.total_locked, 1);
        assert_eq!(destination.locks, vec![&e, LockedTokens { amount: 1, release_ledger: 1_500 }]);
    });
}

#[test]
fn on_transfer_recovery_without_locks_touches_nothing() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // No lockup period configured, so the mint creates no lock.
        on_created(&e, &from, 80, &token);

        on_transfer(&e, &from, &to, 80, 80, &TransferKind::Recovery, &token);

        assert_eq!(get_locked_details(&e, &token, &from).locks.len(), 0);
        assert_eq!(get_locked_details(&e, &token, &to).locks.len(), 0);
    });
}

#[test]
fn on_transfer_recovery_to_same_wallet_keeps_schedule() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 80, &token);

        // A recovery onto the same wallet reduces to a no-op instead of
        // duplicating the entries.
        on_transfer(&e, &from, &from, 80, 80, &TransferKind::Recovery, &token);

        let details = get_locked_details(&e, &token, &from);
        assert_eq!(details.total_locked, 80);
        assert_eq!(details.locks, vec![&e, LockedTokens { amount: 80, release_ledger: 100 }]);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #399)")]
fn migrated_locks_still_enforced_on_destination() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &from, 80, &token);
        on_transfer(&e, &from, &to, 80, 80, &TransferKind::Recovery, &token);

        // The migrated schedule keeps restricting the recovered balance:
        // spending from the new wallet before release is rejected.
        on_transfer(&e, &to, &from, 80, 1, &TransferKind::Standard, &token);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #391)")]
fn migrate_locks_panics_when_destination_aggregate_overflows() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // The destination's lock aggregate already sits at the i128 ceiling,
        // so crediting the migrated entry overflows.
        preset_locks(
            &e,
            &token,
            &to,
            &vec![&e, LockedTokens { amount: i128::MAX, release_ledger: 1_000 }],
        );
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        on_transfer(&e, &from, &to, 100, 100, &TransferKind::Recovery, &token);
    });
}

#[test]
fn migrate_locks_tolerates_lock_shortfall() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let from = Address::generate(&e);
    let to = Address::generate(&e);

    e.as_contract(&module_id, || {
        // Locks exceed the wallet's actual balance (a wrongly seeded preset):
        // the migration moves what the balance covers and never panics.
        preset_locks(
            &e,
            &token,
            &from,
            &vec![&e, LockedTokens { amount: 100, release_ledger: 1_000 }],
        );

        migrate_locks(&e, &token, &from, &to, 50, 50);

        assert_eq!(get_locked_details(&e, &token, &from).total_locked, 50);
        assert_eq!(get_locked_details(&e, &token, &to).total_locked, 50);
    });
}

#[test]
fn on_destroyed_consumes_expired_locks() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 100, &token);

        e.ledger().with_mut(|li| li.sequence_number = 100);
        on_destroyed(&e, &wallet, 100, 60, &token);

        assert_eq!(get_locked_details(&e, &token, &wallet).total_locked, 40);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #399)")]
fn on_destroyed_panics_when_tokens_still_locked() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        set_lockup_period(&e, &token, 100);
        on_created(&e, &wallet, 80, &token);

        on_destroyed(&e, &wallet, 80, 1, &token);
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #390)")]
fn on_created_panics_on_negative_amount() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        on_created(&e, &wallet, -1, &token);
    });
}

#[test]
fn get_locked_amount_excludes_expired() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        preset_locks(
            &e,
            &token,
            &wallet,
            &vec![
                &e,
                LockedTokens { amount: 30, release_ledger: 50 },
                LockedTokens { amount: 20, release_ledger: 1_000 },
            ],
        );

        // Nothing has expired yet: both locks still count.
        assert_eq!(get_locked_amount(&e, &token, &wallet), 50);

        // The 30-token lock has expired; only the 20-token lock remains.
        e.ledger().with_mut(|li| li.sequence_number = 60);
        assert_eq!(get_locked_amount(&e, &token, &wallet), 20);
    });
}

#[test]
fn preset_locks_writes_state() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        let locks = vec![&e, LockedTokens { amount: 40, release_ledger: 500 }];
        preset_locks(&e, &token, &wallet, &locks);

        let details = get_locked_details(&e, &token, &wallet);
        assert_eq!(details.total_locked, 40);
        assert_eq!(details.locks, locks);
        assert!(!is_preset_completed(&e, &token));
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #390)")]
fn preset_locks_panics_on_negative_lock_amount() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        preset_locks(
            &e,
            &token,
            &wallet,
            &vec![&e, LockedTokens { amount: -1, release_ledger: 500 }],
        );
    });
}

#[test]
#[should_panic(expected = "Error(Contract, #395)")]
fn preset_locks_panics_after_preset_completed() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);
    let wallet = Address::generate(&e);

    e.as_contract(&module_id, || {
        mark_preset_completed(&e, &token);
        preset_locks(&e, &token, &wallet, &Vec::new(&e));
    });
}

#[test]
fn mark_preset_completed_flips_flag() {
    let e = Env::default();
    let module_id = e.register(TestInitialLockupPeriodContract, ());
    let token = Address::generate(&e);

    e.as_contract(&module_id, || {
        assert!(!is_preset_completed(&e, &token));

        mark_preset_completed(&e, &token);
        assert!(is_preset_completed(&e, &token));
    });
}
