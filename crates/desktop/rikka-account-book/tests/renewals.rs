use std::path::Path;

use rikka_account_book::{Renewals, Vault};
use rikka_test_keyring::TestKeyring;

const VAULT: Vault = Vault::new("os.rikka.RenewalsTest");

#[test]
fn newest_renewal_stays_whatever_order_saves_run_in() {
    let Some(_keyring) = TestKeyring::unlocked() else {
        return;
    };
    let secret = VAULT.secret(Path::new("/accounts/first"));
    let renewals = Renewals::new(secret.clone(), "Test sign-in");

    let older = renewals.save(&"older");
    let newer = renewals.save(&"newer");
    let kept = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            newer.await.unwrap();
            older.await.unwrap();
            secret.kept::<String>().await.unwrap()
        });

    assert_eq!(kept.as_deref(), Some("newer"));
}
