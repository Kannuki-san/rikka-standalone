use crate::JavaClass;
use crate::codec::parcelables;
use crate::codecs::{Bool, Extras, Int, Long, Named, Text};

impl JavaClass for Account {
    const NAME: &'static str = "android.accounts.Account";
}

impl PartialEq for Account {
    fn eq(&self, other: &Self) -> bool {
        (&self.name, &self.kind) == (&other.name, &other.kind)
    }
}

impl Account {
    /// The account of a name, among those of a kind.
    #[must_use]
    pub fn new(name: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            kind: Some(kind.into()),
            access: None,
        }
    }
}

parcelables! {
    /// Somebody the person is for some service.
    Account {
        name: Text,
        kind: Text,
        access: Text,
    }

    /// The app that looks after all accounts of a kind.
    AuthenticatorDescription {
        kind: Text,
        package: Text,
        label: Int,
        icon: Int,
        small_icon: Int,
        preferences: Int,
        has_own_tokens: Bool,
    }

    /// The person an app is run for.
    UserHandle {
        number: Int,
    }

    /// A service that keeps what an app has in step with an account.
    SyncAdapterType {
        authority: Text,
        account_kind: Text,
        is_visible: Bool,
        uploads: Bool,
        is_always_syncable: Bool,
        allows_parallel: Bool,
        settings: Text,
        package: Text,
    }

    /// What an app wants kept in step with an account.
    SyncRequest {
        extras: Extras,
        flexibility: Long,
        period: Long,
        is_periodic: Bool,
        avoids_metered: Bool,
        is_for_authority: Bool,
        is_expedited: Bool,
        is_expedited_job: Bool,
        account: Named<Account>,
        authority: Text,
    }

    /// Something that is kept in step again and again.
    PeriodicSync {
        account: Named<Account>,
        authority: Text,
        extras: Extras,
        period: Long,
        flexibility: Long,
    }

    /// Something that is brought in step at the moment.
    SyncInfo {
        number: Int,
        account: Named<Account>,
        authority: Text,
        began_at: Long,
    }

    /// How bringing something in step has gone.
    SyncResult {
        was_in_progress: Bool,
        has_too_many_deletions: Bool,
        has_too_many_retries: Bool,
        has_broken_database: Bool,
        wants_full_sync: Bool,
        is_partial_sync_unavailable: Bool,
        has_more: Bool,
        delay_until: Long,
        authentication_failures: Long,
        io_failures: Long,
        parse_failures: Long,
        conflicts: Long,
        inserts: Long,
        updates: Long,
        deletes: Long,
        entries: Long,
        skipped_entries: Long,
    }
}

impl SyncResult {
    /// Whether it is worth another try.
    #[must_use]
    pub fn has_passing_failure(&self) -> bool {
        self.was_in_progress || self.io_failures > 0
    }
}
