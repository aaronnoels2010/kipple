// SPDX-License-Identifier: GPL-3.0-or-later
//! Previews: the tokens and responder behind `kipple-preview://`, the preview kinds and
//! thumbnails (ARCHITECTURE §7.6, ADR-0007).

#![forbid(unsafe_code)]

pub mod kind;
pub mod serve;
pub mod thumbs;
pub mod token;
pub mod vet;

pub use kind::PreviewKind;
pub use serve::{Catalog, Opened, Previewer, Response, Target};
pub use vet::{Purpose, Refusal, Subject, vet};
