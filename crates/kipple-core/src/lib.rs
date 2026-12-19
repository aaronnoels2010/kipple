// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure domain: model, detectors, planners, validator, rename engine. No I/O of any kind.

#![forbid(unsafe_code)]

pub mod category;
pub mod detect;
pub mod enrichment;
pub mod facet;
pub mod identity;
pub mod item;
pub mod journal;
pub mod location;
pub mod marks;
pub mod names;
pub mod open_risk;
pub mod path_serde;
pub mod paths;
pub mod plan;
pub mod rename;
pub mod tidy;
pub mod time;
