// SPDX-License-Identifier: GPL-3.0-or-later
//! Issues: what the Validator found on a Plan (CONTEXT.md). Codes and parameters only: the
//! frontend turns them into text (ADR-0004), so nothing here is a sentence.

use serde::{Deserialize, Serialize};

use crate::names::{NameProblem, NameRules};

/// Which end of an Operation an Issue is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathRole {
    /// What the operation takes from.
    Source,
    /// Where the operation puts something.
    Destination,
}

impl PathRole {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Destination => "destination",
        }
    }
}

/// What a name or a path collides with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConflictWith {
    /// Something on the file system that no earlier operation of the plan moves away.
    Existing,
    /// An earlier operation of the plan puts something at the same place.
    Operation { index: usize },
}

/// Why a path counts as outside the user's locations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outside {
    /// In no Location, and (for a destination) no destination token covers it.
    Unmanaged,
    /// In a Location that is offline or switched off: Kipple only acts on online ones.
    Offline,
    /// Where the path really leads (links followed) can't be told, so containment and
    /// protection can't be checked: refused.
    Unresolvable,
}

impl Outside {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unmanaged => "unmanaged",
            Self::Offline => "offline",
            Self::Unresolvable => "unresolvable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IssueKind {
    /// Two items would end up with the same name. The user picks a [`ConflictResolution`].
    Conflict { with: ConflictWith },
    /// Kipple never changes this path (system folders, app internals, Kipple's own data, the
    /// root of a Location).
    Protected { role: PathRole },
    /// The name breaks the naming rules of the volume it would be on.
    InvalidName {
        role: PathRole,
        /// The offending name, for display only (lossy where it isn't Unicode).
        name: String,
        problem: NameProblem,
        rules: NameRules,
    },
    /// Another program holds the file open (Windows' Restart Manager).
    Locked { app: Option<String> },
    /// An online-only cloud file: its content is never read, and acting on it may force a
    /// download.
    Placeholder,
    /// A path Kipple isn't allowed to act on: no (online) Location holds it.
    OutsideLocations { role: PathRole, why: Outside },
    /// The volume has no Trash or Recycle Bin (or we can't tell). Blocking: only the user's
    /// explicit, per-batch "delete permanently" consent gets past it, and rules never can.
    NoTrashOnVolume,
    /// Source and destination are on different volumes. Refused in the MVP.
    CrossVolumeNotSupported,
    /// The path is in a folder a cloud client syncs, so the change reaches all the user's
    /// devices. Information only. `provider` is a stable code (`icloud_drive`, `onedrive`…).
    SyncRootNotice { provider: String },
}

/// How much an Issue matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// A notice: nothing to resolve.
    Info,
    /// Worth a look; the operation can still be applied.
    Warning,
    /// The operation can't be applied as planned: it needs a resolution or a consent, or it is
    /// skipped.
    Blocking,
}

impl Severity {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Blocking => "blocking",
        }
    }
}

/// An Issue on one operation of a plan, or on the plan as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Issue {
    /// The index into `Plan::operations`; `None` for a notice about the plan as a whole.
    pub operation: Option<usize>,
    #[serde(flatten)]
    pub kind: IssueKind,
}

/// A parameter of an Issue message (the same shapes as the IPC `Param`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IssueParam {
    Text(String),
    Number(u64),
    Bool(bool),
}

impl Issue {
    pub fn new(operation: Option<usize>, kind: IssueKind) -> Self {
        Self { operation, kind }
    }

    pub fn severity(&self) -> Severity {
        match self.kind {
            IssueKind::SyncRootNotice { .. } => Severity::Info,
            IssueKind::Placeholder => Severity::Warning,
            IssueKind::Conflict { .. }
            | IssueKind::Protected { .. }
            | IssueKind::InvalidName { .. }
            | IssueKind::Locked { .. }
            | IssueKind::OutsideLocations { .. }
            | IssueKind::NoTrashOnVolume
            | IssueKind::CrossVolumeNotSupported => Severity::Blocking,
        }
    }

    /// The stable code the UI looks its message up by (`issue.<code>` in `locales/`).
    pub fn code(&self) -> &'static str {
        match self.kind {
            IssueKind::Conflict { .. } => "conflict",
            IssueKind::Protected { .. } => "protected",
            IssueKind::InvalidName { .. } => "invalid_name",
            IssueKind::Locked { .. } => "locked",
            IssueKind::Placeholder => "placeholder",
            IssueKind::OutsideLocations { .. } => "outside_locations",
            IssueKind::NoTrashOnVolume => "no_trash_on_volume",
            IssueKind::CrossVolumeNotSupported => "cross_volume_not_supported",
            IssueKind::SyncRootNotice { .. } => "sync_root_notice",
        }
    }

    /// The parameters of the message, by name. Never a full path: the UI shows the operation's
    /// own item.
    pub fn params(&self) -> Vec<(&'static str, IssueParam)> {
        use IssueParam::{Bool, Number, Text};
        let text = |s: &str| Text(s.to_string());
        match &self.kind {
            IssueKind::Conflict { with } => match with {
                ConflictWith::Existing => vec![("with", text("existing"))],
                ConflictWith::Operation { index } => vec![
                    ("with", text("operation")),
                    ("index", Number(*index as u64)),
                ],
            },
            IssueKind::Protected { role } => vec![("role", text(role.code()))],
            IssueKind::InvalidName {
                role,
                name,
                problem,
                rules,
            } => {
                let mut params = vec![
                    ("role", text(role.code())),
                    ("name", text(name)),
                    ("reason", text(problem.code())),
                    ("rules", text(rules.code())),
                ];
                match problem {
                    NameProblem::IllegalChar(c) => params.push(("char", Text(c.to_string()))),
                    NameProblem::ReservedName(n) => params.push(("reserved", text(n))),
                    NameProblem::TooLong(max) | NameProblem::PathTooLong(max) => {
                        params.push(("max", Number(*max as u64)));
                    }
                    _ => {}
                }
                params
            }
            IssueKind::Locked { app } => {
                let mut params = vec![("known", Bool(app.is_some()))];
                params.extend(app.as_deref().map(|app| ("app", text(app))));
                params
            }
            IssueKind::Placeholder
            | IssueKind::NoTrashOnVolume
            | IssueKind::CrossVolumeNotSupported => Vec::new(),
            IssueKind::OutsideLocations { role, why } => {
                vec![("role", text(role.code())), ("why", text(why.code()))]
            }
            IssueKind::SyncRootNotice { provider } => vec![("provider", text(provider))],
        }
    }
}

/// How the user settles a [`IssueKind::Conflict`] (CONTEXT.md). The UI sends one per conflict or
/// "for all"; applying them is K-4.4 and K-4.9.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    /// Both stay: the incoming name gets a number.
    KeepBoth,
    /// A journaled `Trash(existing)` first, so it can be undone.
    Replace,
    Skip,
}

impl ConflictResolution {
    pub const ALL: &'static [ConflictResolution] = &[Self::KeepBoth, Self::Replace, Self::Skip];

    pub const fn code(self) -> &'static str {
        match self {
            Self::KeepBoth => "keep_both",
            Self::Replace => "replace",
            Self::Skip => "skip",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.code() == code)
    }
}
