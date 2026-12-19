// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows `Thumbnails` adapter: `IShellItemImageFactory`, the generator Explorer uses
//! (images, video, PDF previewers, Office, whatever shell extensions are installed). The COM
//! interface is declared by hand (windows-sys has none): only `GetImage` is called.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{RPC_E_CHANGED_MODE, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::UI::Shell::{
    SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_THUMBNAILONLY,
};
use windows_sys::core::{GUID, HRESULT};

use crate::{PortError, PortResult, Thumbnails};

/// `IID_IShellItemImageFactory`: {BCC18B79-BA16-442F-80C4-8A59C30C463B}.
const IID_SHELL_ITEM_IMAGE_FACTORY: GUID = GUID {
    data1: 0xbcc1_8b79,
    data2: 0xba16,
    data3: 0x442f,
    data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
};

#[repr(C)]
struct Vtable {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_image: unsafe extern "system" fn(*mut c_void, SIZE, i32, *mut HBITMAP) -> HRESULT,
}

#[repr(C)]
struct Factory {
    vtable: *const Vtable,
}

#[derive(Debug, Default, Clone)]
pub struct NativeThumbnails;

impl NativeThumbnails {
    pub fn new() -> Self {
        Self
    }
}

/// Balances a successful `CoInitializeEx` on this thread. A thread that already has a
/// different COM mode keeps it (`RPC_E_CHANGED_MODE`): COM is usable, and not ours to undo.
struct ComScope(bool);

impl ComScope {
    fn enter() -> Option<Self> {
        // SAFETY: no pointer arguments; a matching CoUninitialize follows in `drop`.
        let hr = unsafe { CoInitializeEx(null(), COINIT_MULTITHREADED as u32) };
        match hr {
            h if h >= 0 => Some(Self(true)),
            RPC_E_CHANGED_MODE => Some(Self(false)),
            _ => None,
        }
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx in `enter`, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

impl Thumbnails for NativeThumbnails {
    fn thumbnail(&self, path: &Path, size: u32) -> PortResult<Option<Vec<u8>>> {
        let _com = ComScope::enter().ok_or(PortError::Unsupported)?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut factory: *mut Factory = null_mut();
        // SAFETY: `wide` is NUL-terminated and outlives the call; `factory` receives an
        // interface pointer we release below.
        let hr = unsafe {
            SHCreateItemFromParsingName(
                wide.as_ptr(),
                null_mut(),
                &IID_SHELL_ITEM_IMAGE_FACTORY,
                (&raw mut factory).cast(),
            )
        };
        if hr < 0 || factory.is_null() {
            return Ok(None);
        }
        let edge = i32::try_from(size).unwrap_or(i32::MAX);
        let mut bitmap: HBITMAP = null_mut();
        // SAFETY: `factory` is a live IShellItemImageFactory; `get_image` is its 4th slot and
        // writes one HBITMAP that we own and delete below.
        let hr = unsafe {
            let get_image = (*(*factory).vtable).get_image;
            get_image(
                factory.cast(),
                SIZE { cx: edge, cy: edge },
                // Thumbnails only: without it the shell answers with the file type's icon.
                SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
                &mut bitmap,
            )
        };
        // SAFETY: releases the reference `SHCreateItemFromParsingName` gave us.
        unsafe { ((*(*factory).vtable).release)(factory.cast()) };
        if hr < 0 || bitmap.is_null() {
            return Ok(None);
        }
        let png = png_of(bitmap);
        // SAFETY: `bitmap` is ours (GetImage's contract) and no longer used.
        unsafe { DeleteObject(bitmap.cast()) };
        Ok(png)
    }
}

/// The bitmap as PNG bytes: 32-bit BGRA out of GDI, RGBA into the encoder.
fn png_of(bitmap: HBITMAP) -> Option<Vec<u8>> {
    // SAFETY: BITMAP is plain data, valid when zeroed.
    let mut info: BITMAP = unsafe { std::mem::zeroed() };
    // SAFETY: GetObjectW fills the BITMAP we pass, of the size we say.
    let got = unsafe {
        GetObjectW(
            bitmap.cast(),
            i32::try_from(std::mem::size_of::<BITMAP>()).ok()?,
            (&raw mut info).cast(),
        )
    };
    if got == 0 || info.bmWidth <= 0 || info.bmHeight <= 0 {
        return None;
    }
    let (width, height) = (info.bmWidth as usize, info.bmHeight as usize);
    // SAFETY: BITMAPINFO is plain data, valid when zeroed.
    let mut header: BITMAPINFO = unsafe { std::mem::zeroed() };
    header.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: info.bmWidth,
        // Negative: top-down rows, the order PNG wants.
        biHeight: -info.bmHeight,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    let mut pixels = vec![0u8; width * height * 4];
    // SAFETY: the buffer holds `height` rows of `width` 32-bit pixels, as asked of GetDIBits;
    // the DC is only used for the call and deleted after it.
    let rows = unsafe {
        let dc = CreateCompatibleDC(null_mut());
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            info.bmHeight as u32,
            pixels.as_mut_ptr().cast(),
            &mut header,
            DIB_RGB_COLORS,
        );
        DeleteDC(dc);
        rows
    };
    if rows == 0 {
        return None;
    }
    bgra_to_rgba(&mut pixels);
    encode_png(&pixels, width as u32, height as u32)
}

/// Swaps blue and red. A bitmap without an alpha channel comes back with every alpha 0: that
/// means opaque, not invisible.
fn bgra_to_rgba(pixels: &mut [u8]) {
    let opaque = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        if opaque {
            p[3] = 255;
        }
    }
}

fn encode_png(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().ok()?.write_image_data(rgba).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_without_alpha_is_made_opaque_and_blue_and_red_swap() {
        let mut p = [10, 20, 30, 0, 1, 2, 3, 0];
        bgra_to_rgba(&mut p);
        assert_eq!(p, [30, 20, 10, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn a_bitmap_with_alpha_keeps_it() {
        let mut p = [10, 20, 30, 128, 1, 2, 3, 0];
        bgra_to_rgba(&mut p);
        assert_eq!(p, [30, 20, 10, 128, 3, 2, 1, 0]);
    }
}
