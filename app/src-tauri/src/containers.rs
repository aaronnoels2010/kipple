// SPDX-License-Identifier: GPL-3.0-or-later
//! "Clean up containers" (FUNCTIONAL_PLAN §9a, ADR-0010): what Docker, Colima and the like keep,
//! and the part that is safe to remove. The platform decides what is safe, twice: when it is
//! shown and when it goes. It goes for good, so only after the user confirmed exactly this.

use std::sync::{Mutex, PoisonError};

use kipple_platform::{ContainerCleanup, Containers, Engine, Several, Volume};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use crate::disk::DiskState;
use crate::ipc::Coded;
use crate::plans::{PlansState, blocking};
use crate::space::number;

/// One clean-up at a time.
#[derive(Default)]
pub struct ContainersState(Mutex<()>);

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct SeveralView {
    pub count: u32,
    pub bytes: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct VolumeView {
    pub name: String,
    pub bytes: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct EngineView {
    /// `containers_clean` takes it.
    pub id: String,
    pub name: String,
    pub build_cache: f64,
    pub unnamed_images: SeveralView,
    pub cache_volumes: Vec<VolumeView>,
    /// Build output by their name only: the user looks first.
    pub build_volumes: Vec<VolumeView>,
    /// Shown, never offered.
    pub other_volumes: SeveralView,
    pub unused_images: SeveralView,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ContainersView {
    pub engines: Vec<EngineView>,
    /// Names of engines that don't run now.
    pub stopped: Vec<String>,
}

/// What the user confirmed, for one engine.
#[derive(Debug, Clone, PartialEq, Deserialize, Type)]
pub struct ContainersPick {
    pub engine: String,
    pub build_cache: bool,
    pub unnamed_images: bool,
    /// By name, as they were shown.
    pub volumes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct ContainersCleanedView {
    pub bytes: f64,
    /// Something of it is still there.
    pub incomplete: bool,
}

fn several(s: &Several) -> SeveralView {
    SeveralView {
        count: u32::try_from(s.count).unwrap_or(u32::MAX),
        bytes: number(s.bytes),
    }
}

fn volumes(list: Vec<Volume>) -> Vec<VolumeView> {
    list.into_iter()
        .map(|v| VolumeView {
            name: v.name,
            bytes: number(v.bytes),
        })
        .collect()
}

impl From<Engine> for EngineView {
    fn from(e: Engine) -> Self {
        Self {
            build_cache: number(e.build_cache),
            unnamed_images: several(&e.unnamed_images),
            other_volumes: several(&e.other_volumes),
            unused_images: several(&e.unused_images),
            cache_volumes: volumes(e.cache_volumes),
            build_volumes: volumes(e.build_volumes),
            id: e.id,
            name: e.name,
        }
    }
}

/// What can go without a second look at its name.
pub(crate) fn safe_bytes(found: &Containers) -> f64 {
    let of = |e: &Engine| {
        let volumes: u64 = e.cache_volumes.iter().map(|v| v.bytes).sum();
        e.build_cache + e.unnamed_images.bytes + volumes
    };
    number(found.engines.iter().map(of).sum())
}

/// What the container engines on this computer keep. Asks them: it can take some seconds.
#[tauri::command]
#[specta::specta]
pub async fn containers_look(app: AppHandle) -> Result<ContainersView, Coded> {
    blocking(move || {
        let found = kipple_platform::containers(&app.state::<PlansState>().machine.home);
        Ok(ContainersView {
            engines: found.engines.into_iter().map(Into::into).collect(),
            stopped: found.stopped,
        })
    })
    .await
}

/// Removes what the user confirmed, for good. What is in use or not safe any more stays.
#[tauri::command]
#[specta::specta]
pub async fn containers_clean(
    app: AppHandle,
    pick: ContainersPick,
) -> Result<ContainersCleanedView, Coded> {
    blocking(move || {
        let state = app.state::<ContainersState>();
        let _one = state.0.lock().unwrap_or_else(PoisonError::into_inner);
        let what = ContainerCleanup {
            build_cache: pick.build_cache,
            unnamed_images: pick.unnamed_images,
            volumes: pick.volumes,
        };
        let home = &app.state::<PlansState>().machine.home;
        let done = kipple_platform::clean_containers(home, &pick.engine, &what)
            .map_err(|_| Coded::new("containers_unavailable"))?;
        tracing::info!(
            bytes = done.bytes,
            incomplete = done.incomplete,
            "containers cleaned up"
        );
        app.state::<DiskState>().forget();
        Ok(ContainersCleanedView {
            bytes: number(done.bytes),
            incomplete: done.incomplete,
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_output_and_named_images_are_not_counted_as_safe() {
        let volume = |bytes| Volume {
            name: "v".into(),
            bytes,
        };
        let engine = Engine {
            build_cache: 1,
            unnamed_images: Several { count: 1, bytes: 2 },
            cache_volumes: vec![volume(4)],
            build_volumes: vec![volume(8)],
            other_volumes: Several {
                count: 1,
                bytes: 16,
            },
            unused_images: Several {
                count: 1,
                bytes: 32,
            },
            ..Engine::default()
        };
        let found = Containers {
            engines: vec![engine.clone(), engine],
            stopped: vec![],
        };
        assert!((safe_bytes(&found) - 14.0).abs() < 0.1);
    }
}
