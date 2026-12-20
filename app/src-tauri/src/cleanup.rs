// SPDX-License-Identifier: GPL-3.0-or-later
//! What the detectors found (K-5.6..K-5.8): `candidates_*`, `duplicates_*`, `marks_*` and
//! `detectors_*`. Rows come with their Item as a list row, so a page is one call; the UI sends
//! Item, group and mark IDs, never a path (ADR-0007). Reads use the browse connections; writes
//! (a copy kept, a mark) open their own. Clearing a mark, like changing the thresholds, runs the
//! detectors again; setting one hides what it covers at once.

use std::collections::BTreeMap;
use std::path::PathBuf;

use kipple_core::detect::{DetectorId, GroupId};
use kipple_core::item::ItemId;
use kipple_core::marks::{Mark, MarkId, MarkKind, MarkTarget};
use kipple_engine::marks::{MarkError, MarkRequest};
use kipple_index::{CandidateCursor, IndexDb, StateDb, StoredCandidate};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::analysis::DetectorsProgress;
use crate::ipc::{Coded, Param};
use crate::items::{Browse, ItemView};
use crate::locations::now;
use crate::plans::blocking;

/// Rows per page when the UI doesn't say, and the most it may ask for.
const DEFAULT_LIMIT: u32 = 100;
const MAX_LIMIT: u32 = 500;
/// Duplicate groups per page at most (each comes with its copies).
const MAX_GROUPS: u32 = 100;

/// Count and bytes of one detector's candidates. Bytes are `f64`: no 64-bit integers over IPC.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct DetectorCount {
    /// The detector code (`duplicate`, `installer_old`…).
    pub detector: String,
    pub count: f64,
    pub reclaim_bytes: f64,
}

/// What the Overview meter and the detector cards show; offline Locations are left out.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct CandidatesSummary {
    /// Every detector, in a fixed order, with 0 where nothing was found.
    pub detectors: Vec<DetectorCount>,
    pub count: f64,
    pub reclaim_bytes: f64,
}

/// Where the next page starts; pass back what the last page gave.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
pub struct CandidatesCursor {
    pub reclaim_bytes: f64,
    pub item_id: u32,
}

/// One candidate: the Item, why, how sure, what trashing it frees.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct CandidateView {
    pub item: ItemView,
    pub detector: String,
    /// `high`, `medium` or `low`.
    pub confidence: String,
    /// The reason code; the locale strings take `params` as ICU parameters.
    pub reason: String,
    pub params: BTreeMap<String, Param>,
    pub reclaim_bytes: f64,
    pub group_id: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct CandidatesPage {
    pub candidates: Vec<CandidateView>,
    pub next: Option<CandidatesCursor>,
}

/// A copy in a group of duplicates.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct DuplicateCopy {
    pub item: ItemView,
    /// The copy the group keeps; the others are candidates.
    pub keep: bool,
    pub in_documents: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct DuplicateGroupView {
    pub id: u32,
    /// Bytes of one copy.
    pub size: f64,
    /// What trashing every copy but the kept one frees.
    pub reclaim_bytes: f64,
    pub copies: Vec<DuplicateCopy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct DuplicateGroupsPage {
    pub groups: Vec<DuplicateGroupView>,
    /// Pass it back as `after` for the next page.
    pub next: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MarkKindView {
    /// "Keep this".
    Pinned,
    /// "Never suggest this again".
    NeverSuggest,
}

impl From<MarkKindView> for MarkKind {
    fn from(kind: MarkKindView) -> Self {
        match kind {
            MarkKindView::Pinned => Self::Pinned,
            MarkKindView::NeverSuggest => Self::NeverSuggest,
        }
    }
}

impl From<MarkKind> for MarkKindView {
    fn from(kind: MarkKind) -> Self {
        match kind {
            MarkKind::Pinned => Self::Pinned,
            MarkKind::NeverSuggest => Self::NeverSuggest,
        }
    }
}

/// What a mark covers: one Item, the folder of one Item, or a whole detector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum MarkScope {
    File { item_id: u32 },
    Folder { item_id: u32 },
    Detector { detector: String },
}

/// A stored mark. `path` is for display only.
#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct MarkView {
    pub id: u32,
    pub kind: MarkKindView,
    /// `file`, `folder` or `detector`.
    pub scope: String,
    pub path: Option<String>,
    pub detector: Option<String>,
    /// Milliseconds since the epoch.
    pub created: f64,
}

fn id_u32(id: i64) -> u32 {
    u32::try_from(id).unwrap_or(u32::MAX)
}

fn detector(code: &str) -> Result<DetectorId, Coded> {
    DetectorId::from_code(code).ok_or_else(|| Coded::new("candidates_bad_detector"))
}

fn mark_error(e: &MarkError) -> Coded {
    tracing::warn!(error = %e, "mark failed");
    Coded::new(e.code())
}

/// The reason parameters as ICU parameters: numbers, text and flags (anything else is left out).
fn params(json: Option<&str>) -> BTreeMap<String, Param> {
    let Some(serde_json::Value::Object(map)) = json.and_then(|j| serde_json::from_str(j).ok())
    else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(key, value)| {
            let param = match value {
                serde_json::Value::Number(n) => Param::Number(n.as_f64()?),
                serde_json::Value::String(s) => Param::Text(s),
                serde_json::Value::Bool(b) => Param::Bool(b),
                _ => return None,
            };
            Some((key, param))
        })
        .collect()
}

fn summary(found: &[kipple_index::DetectorSummary]) -> CandidatesSummary {
    let detectors: Vec<DetectorCount> = DetectorId::ALL
        .iter()
        .map(|&d| {
            let s = found.iter().find(|s| s.detector == d);
            DetectorCount {
                detector: d.code().into(),
                count: s.map_or(0.0, |s| s.count as f64),
                reclaim_bytes: s.map_or(0.0, |s| s.reclaim_bytes as f64),
            }
        })
        .collect();
    CandidatesSummary {
        count: detectors.iter().map(|d| d.count).sum(),
        reclaim_bytes: detectors.iter().map(|d| d.reclaim_bytes).sum(),
        detectors,
    }
}

/// Candidates with their Items; one deleted meanwhile is left out.
fn candidate_views(
    db: &IndexDb,
    found: Vec<StoredCandidate>,
) -> Result<Vec<CandidateView>, kipple_index::Error> {
    let ids: Vec<ItemId> = found.iter().map(|c| c.item).collect();
    let mut items: BTreeMap<i64, ItemView> = db
        .browse_items(&ids)?
        .into_iter()
        .map(|i| (i.id.0, ItemView::from(i)))
        .collect();
    Ok(found
        .into_iter()
        .filter_map(|c| {
            Some(CandidateView {
                item: items.remove(&c.item.0)?,
                detector: c.detector.code().into(),
                confidence: c.confidence.code().into(),
                reason: c.reason_code,
                params: params(c.reason_params_json.as_deref()),
                reclaim_bytes: c.reclaim_bytes as f64,
                group_id: c.group.map(|g| id_u32(g.0)),
            })
        })
        .collect())
}

fn group_view(
    db: &IndexDb,
    group: &kipple_index::DuplicateGroup,
) -> Result<DuplicateGroupView, kipple_index::Error> {
    let members = db.group_members(group.id)?;
    let ids: Vec<ItemId> = members.iter().filter_map(|(item, _)| item.id).collect();
    let in_documents: BTreeMap<i64, bool> = members
        .iter()
        .filter_map(|(item, docs)| Some((item.id?.0, *docs)))
        .collect();
    let copies: Vec<DuplicateCopy> = db
        .browse_items(&ids)?
        .into_iter()
        .map(|item| DuplicateCopy {
            keep: Some(item.id) == group.suggested_keep,
            in_documents: in_documents.get(&item.id.0).copied().unwrap_or(false),
            item: ItemView::from(item),
        })
        .collect();
    let reclaim_bytes = copies
        .iter()
        .filter(|c| !c.keep && !c.item.is_placeholder)
        .map(|c| c.item.size)
        .sum();
    Ok(DuplicateGroupView {
        id: id_u32(group.id.0),
        size: group.size as f64,
        reclaim_bytes,
        copies,
    })
}

fn mark_view(mark: &Mark) -> MarkView {
    let (scope, path, detector) = match &mark.target {
        MarkTarget::File(id) => ("file", Some(&id.path), None),
        MarkTarget::Folder(id) => ("folder", Some(&id.path), None),
        MarkTarget::Detector(d) => ("detector", None, Some(d.code().to_string())),
    };
    MarkView {
        id: id_u32(mark.id.0),
        kind: mark.kind.into(),
        scope: scope.into(),
        path: path.map(|p| p.to_string_lossy().into_owned()),
        detector,
        created: (mark.created.0 / 1_000_000) as f64,
    }
}

/// index.db and state.db, for what the commands change.
#[derive(Debug, Clone)]
pub struct Stores {
    pub index: PathBuf,
    pub state: PathBuf,
}

impl Stores {
    fn of(app: &AppHandle) -> Self {
        let index = app.state::<crate::locations::LocationsState>().index_path();
        Self {
            state: index.with_file_name("state.db"),
            index,
        }
    }

    fn open(&self) -> Result<(IndexDb, StateDb), Coded> {
        let index = IndexDb::open(&self.index).map_err(|e| {
            tracing::error!(error = %e, "can't open index.db");
            Coded::new("index_unavailable")
        })?;
        let state = StateDb::open(&self.state).map_err(|e| {
            tracing::error!(error = %e, "can't open state.db");
            Coded::new("state_unavailable")
        })?;
        Ok((index, state))
    }

    /// `item` becomes the copy `group` keeps, and is pinned (`marks::keep_copy`).
    pub fn keep(&self, group: u32, item: u32) -> Result<(), Coded> {
        let (mut index, mut state) = self.open()?;
        let kept = kipple_engine::marks::keep_copy(
            &mut index,
            &mut state,
            GroupId(i64::from(group)),
            ItemId(i64::from(item)),
            now(),
        )
        .map_err(|e| mark_error(&e))?;
        if kept {
            Ok(())
        } else {
            Err(Coded::new("duplicate_not_in_group"))
        }
    }

    pub fn set_mark(&self, kind: MarkKindView, scope: &MarkScope) -> Result<u32, Coded> {
        let request = match scope {
            MarkScope::File { item_id } => MarkRequest::File(ItemId(i64::from(*item_id))),
            MarkScope::Folder { item_id } => MarkRequest::Folder(ItemId(i64::from(*item_id))),
            MarkScope::Detector { detector: code } => MarkRequest::Detector(detector(code)?),
        };
        let (mut index, mut state) = self.open()?;
        kipple_engine::marks::set_mark(&mut index, &mut state, kind.into(), request, now())
            .map(|id| id_u32(id.0))
            .map_err(|e| mark_error(&e))
    }

    pub fn clear_mark(&self, id: u32) -> Result<bool, Coded> {
        let (_, mut state) = self.open()?;
        kipple_engine::marks::clear_mark(&mut state, MarkId(i64::from(id)))
            .map_err(|e| mark_error(&e))
    }

    pub fn marks(&self) -> Result<Vec<MarkView>, Coded> {
        let (_, state) = self.open()?;
        Ok(kipple_engine::marks::marks(&state)
            .map_err(|e| mark_error(&e))?
            .iter()
            .map(mark_view)
            .collect())
    }
}

impl Browse {
    pub fn candidates_summary(&self) -> Result<CandidatesSummary, Coded> {
        Ok(summary(&self.with(IndexDb::candidate_summary)?))
    }

    pub fn candidates_page(
        &self,
        detector_code: Option<&str>,
        cursor: Option<CandidatesCursor>,
        limit: Option<u32>,
    ) -> Result<CandidatesPage, Coded> {
        let detector = detector_code.map(detector).transpose()?;
        let after = cursor.map(|c| CandidateCursor {
            reclaim_bytes: if c.reclaim_bytes.is_finite() && c.reclaim_bytes >= 0.0 {
                c.reclaim_bytes as u64
            } else {
                0
            },
            item: ItemId(i64::from(c.item_id)),
        });
        let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
        self.with(|db| {
            let page = db.candidates(detector, after, limit)?;
            Ok(CandidatesPage {
                candidates: candidate_views(db, page.candidates)?,
                next: page.next.map(|n| CandidatesCursor {
                    reclaim_bytes: n.reclaim_bytes as f64,
                    item_id: id_u32(n.item.0),
                }),
            })
        })
    }

    pub fn duplicate_groups(
        &self,
        after: Option<u32>,
        limit: Option<u32>,
    ) -> Result<DuplicateGroupsPage, Coded> {
        let limit = limit.unwrap_or(MAX_GROUPS).clamp(1, MAX_GROUPS) as usize;
        self.with(|db| {
            let mut found = db.duplicate_groups(after.map(|a| GroupId(i64::from(a))), limit + 1)?;
            let more = found.len() > limit;
            found.truncate(limit);
            let groups = found
                .iter()
                .map(|g| group_view(db, g))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(DuplicateGroupsPage {
                next: more.then(|| groups.last().map(|g| g.id)).flatten(),
                groups,
            })
        })
    }

    pub fn duplicate_group(&self, id: u32) -> Result<DuplicateGroupView, Coded> {
        self.with(|db| {
            db.duplicate_group(GroupId(i64::from(id)))?
                .map(|g| group_view(db, &g))
                .transpose()
        })?
        .ok_or_else(|| Coded::new("duplicate_group_not_found"))
    }
}

fn browse(app: &AppHandle) -> tauri::State<'_, Browse> {
    app.state::<Browse>()
}

/// Count and bytes per detector, for the Overview.
#[tauri::command]
#[specta::specta]
pub async fn candidates_summary(app: AppHandle) -> Result<CandidatesSummary, Coded> {
    blocking(move || browse(&app).candidates_summary()).await
}

/// One page of candidates, biggest first, of one detector or all.
#[tauri::command]
#[specta::specta]
pub async fn candidates_query(
    app: AppHandle,
    detector: Option<String>,
    cursor: Option<CandidatesCursor>,
    limit: Option<u32>,
) -> Result<CandidatesPage, Coded> {
    blocking(move || browse(&app).candidates_page(detector.as_deref(), cursor, limit)).await
}

/// One page of duplicate groups, with their copies, after group `after`.
#[tauri::command]
#[specta::specta]
pub async fn duplicates_groups(
    app: AppHandle,
    after: Option<u32>,
    limit: Option<u32>,
) -> Result<DuplicateGroupsPage, Coded> {
    blocking(move || browse(&app).duplicate_groups(after, limit)).await
}

#[tauri::command]
#[specta::specta]
pub async fn duplicates_group(app: AppHandle, id: u32) -> Result<DuplicateGroupView, Coded> {
    blocking(move || browse(&app).duplicate_group(id)).await
}

/// Keeps this copy of the group (and pins it, so the next run keeps it too); returns the group.
#[tauri::command]
#[specta::specta]
pub async fn duplicates_keep(
    app: AppHandle,
    group_id: u32,
    item_id: u32,
) -> Result<DuplicateGroupView, Coded> {
    blocking(move || {
        Stores::of(&app).keep(group_id, item_id)?;
        browse(&app).duplicate_group(group_id)
    })
    .await
}

/// Pins or never-suggests what `target` names; its candidates go at once.
#[tauri::command]
#[specta::specta]
pub async fn marks_set(
    app: AppHandle,
    kind: MarkKindView,
    target: MarkScope,
) -> Result<u32, Coded> {
    blocking(move || Stores::of(&app).set_mark(kind, &target)).await
}

/// Removes a mark; the detectors run again to bring back what it hid.
#[tauri::command]
#[specta::specta]
pub async fn marks_clear(app: AppHandle, id: u32) -> Result<bool, Coded> {
    blocking(move || {
        let cleared = Stores::of(&app).clear_mark(id)?;
        if cleared {
            app.state::<crate::scans::Scans>().analysis().request(None);
        }
        Ok(cleared)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn marks_list(app: AppHandle) -> Result<Vec<MarkView>, Coded> {
    blocking(move || Stores::of(&app).marks()).await
}

/// Where the hash pass and the detectors are.
#[tauri::command]
#[specta::specta]
pub fn detectors_status(scans: tauri::State<'_, crate::scans::Scans>) -> DetectorsProgress {
    scans.analysis().status()
}

/// Runs the hash pass and every detector over every Location again.
#[tauri::command]
#[specta::specta]
pub fn detectors_run(scans: tauri::State<'_, crate::scans::Scans>) {
    scans.analysis().request(None);
}
