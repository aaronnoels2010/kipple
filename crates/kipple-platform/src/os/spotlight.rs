// SPDX-License-Identifier: GPL-3.0-or-later
//! Spotlight's `kMDItemLastUsedDate` through one `MDQuery` scoped to a folder: the index
//! answers for the whole folder in one call, where asking for each file (`MDItemCreate`) is a
//! round trip per file. Spotlight keeps the date for files opened through Launch Services (a
//! double click in Finder, `open`, Dock drops); it never sets it for a file only read.

use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};

use kipple_core::enrichment::{LastUsedSignal, LastUsedSource};
use kipple_core::time::Timestamp;

type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFArrayRef = *const c_void;
type CFIndex = isize;
type MDQueryRef = *mut c_void;

const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
/// Seconds from 1970-01-01 to CoreFoundation's reference date, 2001-01-01.
const CF_EPOCH_OFFSET: f64 = 978_307_200.0;
/// `kMDQuerySynchronousExecute`: `MDQueryExecute` returns when the results are in.
const MD_QUERY_SYNCHRONOUS: u32 = 1;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFArrayCreate(
        allocator: *const c_void,
        values: *const CFTypeRef,
        count: CFIndex,
        callbacks: *const c_void,
    ) -> CFArrayRef;
    fn CFRelease(object: CFTypeRef);
    fn CFGetTypeID(object: CFTypeRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDateGetTypeID() -> usize;
    fn CFStringGetLength(string: CFStringRef) -> CFIndex;
    fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut c_char,
        size: CFIndex,
        encoding: u32,
    ) -> u8;
    fn CFDateGetAbsoluteTime(date: CFTypeRef) -> f64;
    static kCFTypeArrayCallBacks: c_void;
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn MDQueryCreate(
        allocator: *const c_void,
        query: CFStringRef,
        value_list_attrs: CFArrayRef,
        sorting_attrs: CFArrayRef,
    ) -> MDQueryRef;
    fn MDQuerySetSearchScope(query: MDQueryRef, scope: CFArrayRef, options: u32);
    fn MDQueryExecute(query: MDQueryRef, options: u32) -> u8;
    fn MDQueryGetResultCount(query: MDQueryRef) -> CFIndex;
    fn MDQueryGetAttributeValueOfResultAtIndex(
        query: MDQueryRef,
        name: CFStringRef,
        index: CFIndex,
    ) -> CFTypeRef;
    fn MDQueryGetResultAtIndex(query: MDQueryRef, index: CFIndex) -> CFTypeRef;
    fn MDItemCopyAttribute(item: CFTypeRef, name: CFStringRef) -> CFTypeRef;
}

/// An owned CoreFoundation object, released on drop.
struct Owned(CFTypeRef);

impl Owned {
    /// `None` for the null a failed `Create` returns.
    fn new(object: CFTypeRef) -> Option<Self> {
        (!object.is_null()).then_some(Self(object))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: we own one reference to this object, taken from a `Create` call.
        unsafe { CFRelease(self.0) }
    }
}

fn cf_string(text: &CStr) -> Option<Owned> {
    // SAFETY: `text` is NUL-terminated; the default allocator is the null pointer.
    Owned::new(unsafe {
        CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), CF_STRING_ENCODING_UTF8)
    })
}

fn cf_array(items: &[&Owned]) -> Option<Owned> {
    let raw: Vec<CFTypeRef> = items.iter().map(|o| o.0).collect();
    // SAFETY: `raw` holds live CFTypeRefs, and the array retains them with the standard callbacks.
    Owned::new(unsafe {
        CFArrayCreate(
            std::ptr::null(),
            raw.as_ptr(),
            raw.len() as CFIndex,
            &raw const kCFTypeArrayCallBacks,
        )
    })
}

/// A CFString's text; `None` if `value` isn't a string.
///
/// # Safety
/// `value` must be a live CoreFoundation object.
unsafe fn string_of(value: CFTypeRef) -> Option<Vec<u8>> {
    // SAFETY: the caller promises `value` is a live object; these only read it.
    unsafe {
        if value.is_null() || CFGetTypeID(value) != CFStringGetTypeID() {
            return None;
        }
        let max =
            CFStringGetMaximumSizeForEncoding(CFStringGetLength(value), CF_STRING_ENCODING_UTF8);
        let mut buffer = vec![0u8; usize::try_from(max).ok()? + 1];
        (CFStringGetCString(
            value,
            buffer.as_mut_ptr().cast(),
            buffer.len() as CFIndex,
            CF_STRING_ENCODING_UTF8,
        ) != 0)
            .then(|| {
                buffer.truncate(buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len()));
                buffer
            })
    }
}

/// The files under `root` with a `kMDItemLastUsedDate`, in one query. Empty when Spotlight is
/// off, the volume isn't indexed, or the query can't be made.
pub(crate) fn last_used_under(root: &Path) -> Vec<(PathBuf, LastUsedSignal)> {
    use std::os::unix::ffi::OsStrExt;
    let Ok(root) = std::ffi::CString::new(root.as_os_str().as_bytes()) else {
        return Vec::new();
    };
    let (Some(query_text), Some(path_name), Some(date_name), Some(root)) = (
        cf_string(c"kMDItemLastUsedDate = *"),
        cf_string(c"kMDItemPath"),
        cf_string(c"kMDItemLastUsedDate"),
        cf_string(&root),
    ) else {
        return Vec::new();
    };
    let (Some(attributes), Some(scope)) = (cf_array(&[&date_name]), cf_array(&[&root])) else {
        return Vec::new();
    };
    // SAFETY: all arguments are live objects owned above; the query is released at the end, after
    // the last read of its results.
    unsafe {
        let Some(query) = Owned::new(MDQueryCreate(
            std::ptr::null(),
            query_text.0,
            attributes.0,
            std::ptr::null(),
        )) else {
            return Vec::new();
        };
        let query_ref: MDQueryRef = query.0.cast_mut();
        MDQuerySetSearchScope(query_ref, scope.0, 0);
        if MDQueryExecute(query_ref, MD_QUERY_SYNCHRONOUS) == 0 {
            return Vec::new();
        }
        let count = MDQueryGetResultCount(query_ref);
        let mut found = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
        for index in 0..count {
            // The date is borrowed from the query. The path isn't one of its value attributes: the
            // result item gives it, as a copy this loop owns.
            let date = MDQueryGetAttributeValueOfResultAtIndex(query_ref, date_name.0, index);
            let item = MDQueryGetResultAtIndex(query_ref, index);
            if item.is_null() {
                continue;
            }
            let Some(path) = Owned::new(MDItemCopyAttribute(item, path_name.0)) else {
                continue;
            };
            let Some(path) = string_of(path.0) else {
                continue;
            };
            if date.is_null() || CFGetTypeID(date) != CFDateGetTypeID() {
                continue;
            }
            let secs = CFDateGetAbsoluteTime(date) + CF_EPOCH_OFFSET;
            if !secs.is_finite() {
                continue;
            }
            // Fractions of a second matter for nothing here; whole seconds keep it exact.
            found.push((
                PathBuf::from(std::ffi::OsStr::from_bytes(&path)),
                LastUsedSignal {
                    at: Timestamp::from_secs(secs.floor() as i64),
                    source: LastUsedSource::Spotlight,
                },
            ));
        }
        found
    }
}
