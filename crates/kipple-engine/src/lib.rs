// SPDX-License-Identifier: GPL-3.0-or-later
//! Jobs, scanner, watcher, enrichers, plan store, executor, rule runner, scheduler.

#![forbid(unsafe_code)]

pub mod archive_listing;
pub mod detect;
pub mod enrich;
pub mod executor;
pub mod hash;
pub mod jobs;
pub mod locations;
pub mod marks;
pub mod plans;
pub mod platform_facts;
pub mod recovery;
pub mod rename;
pub mod scan;
pub mod validator;
