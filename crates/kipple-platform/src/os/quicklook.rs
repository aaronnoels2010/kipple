// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS `Thumbnails` adapter: QuickLookThumbnailing, the same generators Finder uses (HEIC,
//! PDF, video, iWork, anything an installed QuickLook extension handles).

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::AnyThread;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSData, NSDictionary, NSError, NSString, NSURL};
use objc2_quick_look_thumbnailing::{
    QLThumbnailGenerationRequest, QLThumbnailGenerationRequestRepresentationTypes,
    QLThumbnailGenerator, QLThumbnailRepresentation,
};

use crate::{PortError, PortResult, Thumbnails};

/// Longer than any thumbnail should take; a hung QuickLook extension must not hang a job.
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Default, Clone)]
pub struct NativeThumbnails;

impl NativeThumbnails {
    pub fn new() -> Self {
        Self
    }
}

impl Thumbnails for NativeThumbnails {
    fn thumbnail(&self, path: &Path, size: u32) -> PortResult<Option<Vec<u8>>> {
        let path = path.to_str().ok_or(PortError::Unsupported)?;
        let (tx, rx) = mpsc::channel::<Option<Vec<u8>>>();
        let handler = RcBlock::new(
            move |rep: *mut QLThumbnailRepresentation, _err: *mut NSError| {
                // SAFETY: QuickLook passes either null or a valid representation, alive for the call.
                let png = unsafe { rep.as_ref() }.and_then(png_of);
                let _ = tx.send(png);
            },
        );
        // SAFETY: plain Objective-C calls with valid arguments; the block outlives the request
        // because we wait for its answer (or give up after TIMEOUT, when the late call finds the
        // channel closed and drops its result).
        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(path));
            let request =
                QLThumbnailGenerationRequest::initWithFileAtURL_size_scale_representationTypes(
                    QLThumbnailGenerationRequest::alloc(),
                    &url,
                    CGSize::new(f64::from(size), f64::from(size)),
                    // Pixels, not points: a scale of 1 gives exactly `size` pixels.
                    1.0,
                    QLThumbnailGenerationRequestRepresentationTypes::Thumbnail
                        | QLThumbnailGenerationRequestRepresentationTypes::Icon,
                );
            QLThumbnailGenerator::sharedGenerator()
                .generateBestRepresentationForRequest_completionHandler(&request, &handler);
        }
        match rx.recv_timeout(TIMEOUT) {
            Ok(png) => Ok(png),
            Err(_) => Ok(None),
        }
    }
}

/// The representation as PNG bytes. `None` for a generic icon: QuickLook falls back to the file
/// type's icon when it can't read the content, and that is no thumbnail (the UI draws its own).
fn png_of(rep: &QLThumbnailRepresentation) -> Option<Vec<u8>> {
    // SAFETY: the calls only read the representation and make new objects.
    unsafe {
        if rep.r#type() == objc2_quick_look_thumbnailing::QLThumbnailRepresentationType::Icon {
            return None;
        }
        let image = rep.CGImage();
        let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &image);
        let data: objc2::rc::Retained<NSData> = bitmap
            .representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())?;
        Some(data.to_vec())
    }
}
