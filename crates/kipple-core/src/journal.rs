// SPDX-License-Identifier: GPL-3.0-or-later
//! The vocabulary of the journal and of applying a plan (ADR-0002, ARCHITECTURE §6.2, §7.2):
//! the status of a batch and of its entries, the codes a failed entry carries, and the apply
//! policy. Pure data: the codes are what `state.db` stores and the UI turns into text
//! (ADR-0004), so none of them is a sentence and an existing code never changes.

use serde::{Deserialize, Serialize};

/// Where a batch is in its life (`batch.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    /// Written ahead and being applied. Still this after a crash: startup turns it into
    /// `Interrupted` (K-4.7).
    Running,
    /// Every entry is done.
    Completed,
    /// Finished, but some entries were skipped, failed or have an unknown outcome.
    Partial,
    Interrupted,
    RolledBack,
}

impl BatchStatus {
    pub const ALL: &'static [BatchStatus] = &[
        Self::Running,
        Self::Completed,
        Self::Partial,
        Self::Interrupted,
        Self::RolledBack,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Partial => "partial",
            Self::Interrupted => "interrupted",
            Self::RolledBack => "rolled_back",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.code() == code)
    }
}

/// Where one journal entry (one step of one operation) is (`journal_entry.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryStatus {
    /// Written ahead, not known to be finished. After a crash the file system tells which way
    /// it went (K-4.7, by identity).
    Pending,
    Done,
    /// Tried and it didn't work; the error code says why. Nothing changed.
    Failed,
    /// Not tried: the Validator's blocking Issue, an earlier step that failed, or the apply
    /// policy. The error code says why.
    Skipped,
    /// It happened, but not what came of it (a trashed item whose location couldn't be told).
    Unknown,
}

impl EntryStatus {
    pub const ALL: &'static [EntryStatus] = &[
        Self::Pending,
        Self::Done,
        Self::Failed,
        Self::Skipped,
        Self::Unknown,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.code() == code)
    }
}

/// Why an entry didn't get done: the codes behind the "12 files skipped" report (ARCHITECTURE
/// §7.2). **Retry** makes a plan from the entries grouped by these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Another program holds the file (param `app` when known).
    LockedByProcess,
    PermissionDenied,
    /// Windows' Controlled Folder Access blocked the write.
    ControlledFolderAccess,
    /// The source (param `role` = `source`) or the destination folder is gone.
    NotFound,
    DiskFull,
    NameInvalid,
    NoTrashOnVolume,
    CrossDeviceNotSupported,
    /// The file at the path isn't the one the plan was made for.
    IdentityMismatch,
    /// It is the same file, but its content changed since the plan was made.
    ContentChanged,
    /// Something is at the destination (or the Validator found a conflict).
    Conflict,
    /// A folder to remove isn't empty.
    NotEmpty,
    /// A path outside the online Locations or a protected one (Validator).
    Protected,
    /// The Trash took the item but couldn't say where: it can't be restored by Kipple.
    TrashLocationUnknown,
    /// An earlier step of the same operation failed.
    PreviousStepFailed,
    /// The app stopped before this step ran, and the batch was rolled back instead of resumed.
    Interrupted,
    /// The app stopped during this step, and the file system no longer says what came of it
    /// (the file is at none of the places the step knows). Never guessed (ADR-0002).
    OutcomeUnknown,
    /// Anything else the OS said (the OS error code is not kept: it names no file, but it also
    /// helps nobody).
    Io,
}

impl ErrorCode {
    pub const ALL: &'static [ErrorCode] = &[
        Self::LockedByProcess,
        Self::PermissionDenied,
        Self::ControlledFolderAccess,
        Self::NotFound,
        Self::DiskFull,
        Self::NameInvalid,
        Self::NoTrashOnVolume,
        Self::CrossDeviceNotSupported,
        Self::IdentityMismatch,
        Self::ContentChanged,
        Self::Conflict,
        Self::NotEmpty,
        Self::Protected,
        Self::TrashLocationUnknown,
        Self::PreviousStepFailed,
        Self::Interrupted,
        Self::OutcomeUnknown,
        Self::Io,
    ];

    /// The stable code stored in `state.db` and shown by the UI (`apply.error.<code>`).
    pub const fn code(self) -> &'static str {
        match self {
            Self::LockedByProcess => "locked_by_process",
            Self::PermissionDenied => "permission_denied",
            Self::ControlledFolderAccess => "controlled_folder_access",
            Self::NotFound => "not_found",
            Self::DiskFull => "disk_full",
            Self::NameInvalid => "name_invalid",
            Self::NoTrashOnVolume => "no_trash_on_volume",
            Self::CrossDeviceNotSupported => "cross_device_not_supported",
            Self::IdentityMismatch => "identity_mismatch",
            Self::ContentChanged => "content_changed",
            Self::Conflict => "conflict",
            Self::NotEmpty => "not_empty",
            Self::Protected => "protected",
            Self::TrashLocationUnknown => "trash_location_unknown",
            Self::PreviousStepFailed => "previous_step_failed",
            Self::Interrupted => "interrupted",
            Self::OutcomeUnknown => "outcome_unknown",
            Self::Io => "io",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.code() == code)
    }
}

/// What to do when a plan is bigger than the policy allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnExceed {
    /// Stop and ask the user (a manual apply; a rule's run pauses).
    Ask,
    /// Refuse.
    Abort,
}

/// The limits of one apply (ADR-0002 §8, ARCHITECTURE §7.2): `{ max_ops, max_bytes, on_exceed,
/// allow_permanent_delete }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyPolicy {
    /// More operations than this exceed the policy. `None`: no limit.
    pub max_ops: Option<usize>,
    /// More bytes (the sizes of the sources) than this. `None`: no limit.
    pub max_bytes: Option<u64>,
    pub on_exceed: OnExceed,
    /// Whether a volume without a Trash may be deleted from permanently, with the user's
    /// consent. **Always false for rules.**
    pub allow_permanent_delete: bool,
}

impl ApplyPolicy {
    /// Rules pause and ask at 100 files, and can never delete permanently.
    pub const RULE_DEFAULT_MAX_OPS: usize = 100;

    /// A manual apply: no limits (the user has seen the dry run), permanent deletion allowed
    /// where they consent to it.
    pub const fn manual() -> Self {
        Self {
            max_ops: None,
            max_bytes: None,
            on_exceed: OnExceed::Ask,
            allow_permanent_delete: true,
        }
    }

    /// An automatic rule: pauses past 100 operations, never deletes permanently.
    pub const fn rule() -> Self {
        Self {
            max_ops: Some(Self::RULE_DEFAULT_MAX_OPS),
            max_bytes: None,
            on_exceed: OnExceed::Ask,
            allow_permanent_delete: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_are_unique() {
        fn check<T: Copy + PartialEq + std::fmt::Debug>(
            all: &[T],
            code: fn(T) -> &'static str,
            from: fn(&str) -> Option<T>,
        ) {
            let mut seen = std::collections::HashSet::new();
            for &v in all {
                assert!(seen.insert(code(v)), "{v:?} repeats a code");
                assert_eq!(from(code(v)), Some(v));
            }
            assert_eq!(from("nope"), None);
        }
        check(BatchStatus::ALL, BatchStatus::code, BatchStatus::from_code);
        check(EntryStatus::ALL, EntryStatus::code, EntryStatus::from_code);
        check(ErrorCode::ALL, ErrorCode::code, ErrorCode::from_code);
    }

    #[test]
    fn serde_names_are_the_codes() {
        for &v in ErrorCode::ALL {
            assert_eq!(
                serde_json::to_string(&v).unwrap(),
                format!("\"{}\"", v.code())
            );
        }
        for &v in EntryStatus::ALL {
            assert_eq!(
                serde_json::to_string(&v).unwrap(),
                format!("\"{}\"", v.code())
            );
        }
        for &v in BatchStatus::ALL {
            assert_eq!(
                serde_json::to_string(&v).unwrap(),
                format!("\"{}\"", v.code())
            );
        }
    }

    #[test]
    fn rules_never_delete_permanently_and_pause_at_a_hundred() {
        let rule = ApplyPolicy::rule();
        assert!(!rule.allow_permanent_delete);
        assert_eq!(rule.max_ops, Some(100));
        assert!(ApplyPolicy::manual().allow_permanent_delete);
    }
}
