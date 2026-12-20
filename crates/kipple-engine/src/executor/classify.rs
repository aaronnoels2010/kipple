// SPDX-License-Identifier: GPL-3.0-or-later
//! Turning what went wrong into the codes of ARCHITECTURE §7.2: an I/O error, a Trash error or
//! one of the Validator's blocking Issues. Codes and small parameters only, never a path or an
//! OS message (ADR-0004, ARCHITECTURE §10).

use std::io;

use kipple_core::journal::ErrorCode;
use kipple_core::plan::{Issue, IssueKind, PathRole};
use kipple_platform::{Os, TrashError};

/// An error code with its parameters (`error_params_json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorInfo {
    pub code: ErrorCode,
    /// Which end of the operation it is about, where that matters.
    pub role: Option<PathRole>,
    /// The program holding the file (`LockedByProcess`).
    pub app: Option<String>,
    /// A short stable word for a case the code alone doesn't tell (`into_itself`).
    pub reason: Option<&'static str>,
}

impl ErrorInfo {
    pub const fn new(code: ErrorCode) -> Self {
        Self {
            code,
            role: None,
            app: None,
            reason: None,
        }
    }

    pub const fn at(mut self, role: PathRole) -> Self {
        self.role = Some(role);
        self
    }

    pub const fn because(mut self, reason: &'static str) -> Self {
        self.reason = Some(reason);
        self
    }

    /// The parameters as the JSON object the journal stores; `None` if there are none.
    pub fn params_json(&self) -> Option<String> {
        let mut params = serde_json::Map::new();
        if let Some(role) = self.role {
            params.insert("role".into(), role.code().into());
        }
        if let Some(app) = &self.app {
            params.insert("app".into(), app.clone().into());
        }
        if let Some(reason) = self.reason {
            params.insert("reason".into(), reason.into());
        }
        (!params.is_empty()).then(|| serde_json::Value::Object(params).to_string())
    }
}

/// What the OS reported while changing a file. `role` says which end of the operation it was.
/// `controlled_folder_access`: Windows' ransomware protection is on, which makes a refused write
/// look like any other access-denied error.
pub fn from_io(
    error: &io::Error,
    role: PathRole,
    os: Os,
    controlled_folder_access: bool,
) -> ErrorInfo {
    use io::ErrorKind as K;
    // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION: another program has the file open.
    const WINDOWS_IN_USE: [i32; 2] = [32, 33];
    if os == Os::Windows
        && error
            .raw_os_error()
            .is_some_and(|c| WINDOWS_IN_USE.contains(&c))
    {
        return ErrorInfo::new(ErrorCode::LockedByProcess);
    }
    let code = match error.kind() {
        K::NotFound => return ErrorInfo::new(ErrorCode::NotFound).at(role),
        K::PermissionDenied | K::ReadOnlyFilesystem => {
            if os == Os::Windows && controlled_folder_access {
                ErrorCode::ControlledFolderAccess
            } else {
                ErrorCode::PermissionDenied
            }
        }
        K::AlreadyExists => ErrorCode::Conflict,
        K::StorageFull | K::QuotaExceeded => ErrorCode::DiskFull,
        K::DirectoryNotEmpty => ErrorCode::NotEmpty,
        K::CrossesDevices => ErrorCode::CrossDeviceNotSupported,
        K::InvalidFilename | K::InvalidInput => {
            return ErrorInfo::new(ErrorCode::NameInvalid).at(role);
        }
        _ => ErrorCode::Io,
    };
    ErrorInfo::new(code)
}

pub fn from_trash(error: &TrashError, os: Os, controlled_folder_access: bool) -> ErrorInfo {
    match error {
        TrashError::NoTrash => ErrorInfo::new(ErrorCode::NoTrashOnVolume),
        TrashError::NotFound | TrashError::GoneFromTrash => {
            ErrorInfo::new(ErrorCode::NotFound).at(PathRole::Source)
        }
        TrashError::Exists => ErrorInfo::new(ErrorCode::Conflict),
        TrashError::PermissionDenied => {
            let denied = io::Error::from(io::ErrorKind::PermissionDenied);
            from_io(&denied, PathRole::Source, os, controlled_folder_access)
        }
        TrashError::Io(e) => from_io(e, PathRole::Source, os, controlled_folder_access),
        TrashError::Unsupported => ErrorInfo::new(ErrorCode::Io),
    }
}

/// A Validator Issue that blocks an operation, as the reason the Executor skipped it.
/// `None` for the ones that don't block.
pub fn from_issue(issue: &Issue) -> Option<ErrorInfo> {
    Some(match &issue.kind {
        IssueKind::Conflict { .. } => ErrorInfo::new(ErrorCode::Conflict),
        IssueKind::Protected { role } | IssueKind::OutsideLocations { role, .. } => {
            ErrorInfo::new(ErrorCode::Protected).at(*role)
        }
        IssueKind::InvalidName { role, .. } => ErrorInfo::new(ErrorCode::NameInvalid).at(*role),
        IssueKind::Locked { app } => ErrorInfo {
            app: app.clone(),
            ..ErrorInfo::new(ErrorCode::LockedByProcess)
        },
        IssueKind::NoTrashOnVolume => ErrorInfo::new(ErrorCode::NoTrashOnVolume),
        IssueKind::CrossVolumeNotSupported => ErrorInfo::new(ErrorCode::CrossDeviceNotSupported),
        IssueKind::Placeholder | IssueKind::SyncRootNotice { .. } => return None,
    })
}

/// Why an operation is skipped, from the blocking Issues found for it: the first one with a
/// code of its own. A blocking Issue with none (one added to the Validator without a code here)
/// still stops the operation, as a conflict: never run it for lack of a name for the reason.
pub fn skip_reason(blocking: &[&Issue]) -> Option<ErrorInfo> {
    blocking
        .iter()
        .find_map(|issue| from_issue(issue))
        .or_else(|| (!blocking.is_empty()).then(|| ErrorInfo::new(ErrorCode::Conflict)))
}

#[cfg(test)]
mod tests {
    use io::ErrorKind as K;

    use super::*;

    fn io_code(kind: K, os: Os, cfa: bool) -> ErrorCode {
        from_io(&io::Error::from(kind), PathRole::Source, os, cfa).code
    }

    #[test]
    fn io_errors_get_the_codes_of_the_architecture() {
        let mac = Os::MacOs;
        assert_eq!(io_code(K::NotFound, mac, false), ErrorCode::NotFound);
        assert_eq!(
            io_code(K::PermissionDenied, mac, false),
            ErrorCode::PermissionDenied
        );
        assert_eq!(
            io_code(K::ReadOnlyFilesystem, mac, false),
            ErrorCode::PermissionDenied
        );
        assert_eq!(io_code(K::AlreadyExists, mac, false), ErrorCode::Conflict);
        assert_eq!(io_code(K::StorageFull, mac, false), ErrorCode::DiskFull);
        assert_eq!(
            io_code(K::DirectoryNotEmpty, mac, false),
            ErrorCode::NotEmpty
        );
        assert_eq!(
            io_code(K::CrossesDevices, mac, false),
            ErrorCode::CrossDeviceNotSupported
        );
        assert_eq!(
            io_code(K::InvalidFilename, mac, false),
            ErrorCode::NameInvalid
        );
        assert_eq!(io_code(K::TimedOut, mac, false), ErrorCode::Io);
    }

    #[test]
    fn controlled_folder_access_only_counts_on_windows() {
        assert_eq!(
            io_code(K::PermissionDenied, Os::Windows, true),
            ErrorCode::ControlledFolderAccess
        );
        assert_eq!(
            io_code(K::PermissionDenied, Os::Windows, false),
            ErrorCode::PermissionDenied
        );
        assert_eq!(
            io_code(K::PermissionDenied, Os::Linux, true),
            ErrorCode::PermissionDenied
        );
    }

    #[test]
    fn a_windows_sharing_violation_means_another_program_has_the_file() {
        let sharing = io::Error::from_raw_os_error(32);
        assert_eq!(
            from_io(&sharing, PathRole::Source, Os::Windows, false).code,
            ErrorCode::LockedByProcess
        );
        // The same number elsewhere is something else.
        assert_ne!(
            from_io(&sharing, PathRole::Source, Os::Linux, false).code,
            ErrorCode::LockedByProcess
        );
    }

    #[test]
    fn trash_errors_get_codes_too() {
        let code = |e| from_trash(&e, Os::MacOs, false).code;
        assert_eq!(code(TrashError::NoTrash), ErrorCode::NoTrashOnVolume);
        assert_eq!(code(TrashError::NotFound), ErrorCode::NotFound);
        assert_eq!(code(TrashError::Exists), ErrorCode::Conflict);
        assert_eq!(
            code(TrashError::PermissionDenied),
            ErrorCode::PermissionDenied
        );
        assert_eq!(code(TrashError::Unsupported), ErrorCode::Io);
    }

    #[test]
    fn issues_that_block_become_skip_reasons_and_the_others_do_not() {
        use kipple_core::plan::ConflictWith;
        let issue = |kind| Issue::new(Some(0), kind);
        let info = from_issue(&issue(IssueKind::Locked {
            app: Some("Word".into()),
        }))
        .unwrap();
        assert_eq!(info.code, ErrorCode::LockedByProcess);
        assert_eq!(info.params_json().as_deref(), Some(r#"{"app":"Word"}"#));
        assert_eq!(
            from_issue(&issue(IssueKind::Conflict {
                with: ConflictWith::Existing
            }))
            .unwrap()
            .code,
            ErrorCode::Conflict
        );
        assert_eq!(
            from_issue(&issue(IssueKind::NoTrashOnVolume)).unwrap().code,
            ErrorCode::NoTrashOnVolume
        );
        assert!(from_issue(&issue(IssueKind::Placeholder)).is_none());
        assert!(
            from_issue(&issue(IssueKind::SyncRootNotice {
                provider: "onedrive".into()
            }))
            .is_none()
        );
    }

    #[test]
    fn a_blocking_issue_without_a_code_still_skips_the_operation() {
        let issue = Issue::new(Some(0), IssueKind::Placeholder);
        // Not blocking, so the Executor never passes it: this is the safety net's contract.
        assert_eq!(skip_reason(&[]), None);
        assert_eq!(
            skip_reason(&[&issue]).map(|i| i.code),
            Some(ErrorCode::Conflict)
        );
        let locked = Issue::new(Some(0), IssueKind::Locked { app: None });
        assert_eq!(
            skip_reason(&[&issue, &locked]).map(|i| i.code),
            Some(ErrorCode::LockedByProcess)
        );
    }

    #[test]
    fn parameters_are_small_json_and_never_a_path() {
        assert_eq!(ErrorInfo::new(ErrorCode::Io).params_json(), None);
        let info = ErrorInfo::new(ErrorCode::NotFound).at(PathRole::Destination);
        assert_eq!(
            info.params_json().as_deref(),
            Some(r#"{"role":"destination"}"#)
        );
        let info = ErrorInfo::new(ErrorCode::Conflict).because("into_itself");
        assert_eq!(
            info.params_json().as_deref(),
            Some(r#"{"reason":"into_itself"}"#)
        );
    }
}
