use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Mutex, OnceLock};

use serde_json::{Map, Value};
use vidcut_project::camera_raw::{
    BRAW_BLACK_LEVEL_RANGE, BRAW_CONTRAST_RANGE, BRAW_DEFAULT_KELVIN, BRAW_MIDPOINT_RANGE,
    BRAW_ROLLOFF_RANGE, BRAW_SATURATION_RANGE, BRAW_WHITE_LEVEL_RANGE, BrawColorSpace, BrawGamma,
    BrawLutSource, BrawSettings, EXPOSURE_RANGE, KELVIN_RANGE, RawColorScience, RawDecodeQuality,
    RawFormat, RawInfo, ResolvedCameraRaw, ResolvedRawParams, TINT_RANGE, WhiteBalancePreset,
    sidecar_path,
};
use vidcut_project::model::{MediaInfo, VideoInfo};
use vidcut_project::time::Rational;

use crate::error::{Error, Result};
use crate::ffmpeg::{ffi, format, frame};

const PIPELINE_CPU: u32 = u32::from_be_bytes(*b"cpub");
const RES_TYPE_CPU: u32 = u32::from_be_bytes(*b"cpub");

const RES_FULL: u32 = u32::from_be_bytes(*b"full");
const RES_HALF: u32 = u32::from_be_bytes(*b"half");
const RES_QUARTER: u32 = u32::from_be_bytes(*b"qrtr");
const RES_EIGHTH: u32 = u32::from_be_bytes(*b"eith");

const FMT_RGBAF32: u32 = u32::from_be_bytes(*b"f32l");

const CLIP_ATTR_COLOR_SCIENCE_GEN: u32 = u32::from_be_bytes(*b"csgn");
const CLIP_ATTR_GAMMA: u32 = u32::from_be_bytes(*b"gama");
const CLIP_ATTR_GAMUT: u32 = u32::from_be_bytes(*b"gamt");
const CLIP_ATTR_TONE_CONTRAST: u32 = u32::from_be_bytes(*b"tcon");
const CLIP_ATTR_TONE_SATURATION: u32 = u32::from_be_bytes(*b"tsat");
const CLIP_ATTR_TONE_MIDPOINT: u32 = u32::from_be_bytes(*b"tmid");
const CLIP_ATTR_TONE_HIGHLIGHTS: u32 = u32::from_be_bytes(*b"thih");
const CLIP_ATTR_TONE_SHADOWS: u32 = u32::from_be_bytes(*b"tsha");
const CLIP_ATTR_TONE_VIDEO_BLACK: u32 = u32::from_be_bytes(*b"tvbl");
const CLIP_ATTR_TONE_BLACK: u32 = u32::from_be_bytes(*b"tblk");
const CLIP_ATTR_TONE_WHITE: u32 = u32::from_be_bytes(*b"twit");
const CLIP_ATTR_HIGHLIGHT_RECOVERY: u32 = u32::from_be_bytes(*b"hlry");
const CLIP_ATTR_POST_3D_LUT_MODE: u32 = u32::from_be_bytes(*b"lutm");
const CLIP_ATTR_GAMUT_COMPRESSION: u32 = u32::from_be_bytes(*b"gace");

const FRAME_ATTR_KELVIN: u32 = u32::from_be_bytes(*b"wbkv");
const FRAME_ATTR_TINT: u32 = u32::from_be_bytes(*b"wbtn");
const FRAME_ATTR_EXPOSURE: u32 = u32::from_be_bytes(*b"expo");
const FRAME_ATTR_ISO: u32 = u32::from_be_bytes(*b"fiso");

#[cfg(windows)]
const VT_I2: u32 = 2;
#[cfg(windows)]
const VT_I4: u32 = 3;
#[cfg(windows)]
const VT_R4: u32 = 4;
#[cfg(windows)]
const VT_R8: u32 = 5;
#[cfg(windows)]
const VT_BSTR: u32 = 8;
#[cfg(windows)]
const VT_UI2: u32 = 18;
#[cfg(windows)]
const VT_UI4: u32 = 19;

#[cfg(not(windows))]
const VT_I2: u32 = u32::from_be_bytes(*b"s16 ");
#[cfg(not(windows))]
const VT_I4: u32 = u32::from_be_bytes(*b"s32 ");
#[cfg(not(windows))]
const VT_R4: u32 = u32::from_be_bytes(*b"fl32");
#[cfg(not(windows))]
const VT_R8: u32 = u32::from_be_bytes(*b"fl64");
#[cfg(not(windows))]
const VT_BSTR: u32 = u32::from_be_bytes(*b"str ");
#[cfg(not(windows))]
const VT_UI2: u32 = u32::from_be_bytes(*b"u16 ");
#[cfg(not(windows))]
const VT_UI4: u32 = u32::from_be_bytes(*b"u32 ");

const SDK_MISSING_MSG: &str = "Blackmagic RAW SDK is not installed; install the Blackmagic RAW SDK or set the SDK path in Preferences";

fn configured_sdk_path() -> &'static Mutex<PathBuf> {
    static PATH: OnceLock<Mutex<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| Mutex::new(PathBuf::new()))
}

pub fn set_sdk_path(path: &Path) {
    if let Ok(mut guard) = configured_sdk_path().lock() {
        *guard = path.to_path_buf();
    }
}

pub(crate) fn is_braw_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("braw"))
}

fn lib_filename() -> &'static str {
    #[cfg(windows)]
    {
        "BlackmagicRawAPI.dll"
    }
    #[cfg(target_os = "macos")]
    {
        "BlackmagicRawAPI"
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        "libBlackmagicRawAPI.so"
    }
}

fn resolve_candidate(p: &Path) -> Option<PathBuf> {
    if p.as_os_str().is_empty() {
        return None;
    }
    if p.is_file() {
        return Some(p.to_path_buf());
    }
    if p.is_dir() {
        let direct = p.join(lib_filename());
        if direct.is_file() {
            return Some(direct);
        }
        #[cfg(target_os = "macos")]
        {
            let fw = p
                .join("BlackmagicRawAPI.framework")
                .join("BlackmagicRawAPI");
            if fw.is_file() {
                return Some(fw);
            }
        }
    }
    None
}

fn sdk_search_candidates(configured: &Path, env_val: Option<&str>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = resolve_candidate(configured) {
        out.push(p);
    }
    if let Some(val) = env_val
        && let Some(p) = resolve_candidate(Path::new(val))
    {
        out.push(p);
    }
    #[cfg(windows)]
    let defaults: &[&str] = &[
        r"C:\Program Files\Blackmagic Design\Blackmagic RAW\Blackmagic RAW SDK\Win\Libraries\BlackmagicRawAPI.dll",
        r"C:\Program Files\Blackmagic Design\Blackmagic RAW\Blackmagic RAW Player\BlackmagicRawAPI.dll",
        r"C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore\BlackmagicRawAPI\BlackmagicRawAPI.dll",
    ];
    #[cfg(target_os = "macos")]
    let defaults: &[&str] = &[
        "/Applications/Blackmagic RAW/Blackmagic RAW SDK/Mac/Libraries/BlackmagicRawAPI.framework/BlackmagicRawAPI",
        "/Library/Frameworks/BlackmagicRawAPI.framework/BlackmagicRawAPI",
        "/Applications/Blackmagic RAW/Blackmagic RAW Player.app/Contents/Frameworks/BlackmagicRawAPI.framework/BlackmagicRawAPI",
    ];
    #[cfg(not(any(windows, target_os = "macos")))]
    let defaults: &[&str] = &[
        "/usr/lib/blackmagic/BlackmagicRAWSDK/Linux/Libraries/libBlackmagicRawAPI.so",
        "/opt/blackmagic/BlackmagicRAWSDK/Linux/Libraries/libBlackmagicRawAPI.so",
    ];
    for d in defaults {
        let p = Path::new(d);
        if p.is_file() && !out.iter().any(|e| e == p) {
            out.push(p.to_path_buf());
        }
    }
    out
}

fn resolution_scale_fourcc(q: RawDecodeQuality) -> u32 {
    match q {
        RawDecodeQuality::Full => RES_FULL,
        RawDecodeQuality::Half => RES_HALF,
        RawDecodeQuality::Quarter => RES_QUARTER,
        RawDecodeQuality::Eighth => RES_EIGHTH,
    }
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}

#[cfg(not(windows))]
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    bytes: [u8; 16],
}

#[cfg(windows)]
type RefIid = *const Guid;
#[cfg(not(windows))]
type RefIid = Guid;

#[cfg(windows)]
const fn make_iid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    Guid { d1, d2, d3, d4 }
}

#[cfg(not(windows))]
const fn make_iid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Guid {
    let b1 = d1.to_be_bytes();
    let b2 = d2.to_be_bytes();
    let b3 = d3.to_be_bytes();
    Guid {
        bytes: [
            b1[0], b1[1], b1[2], b1[3], b2[0], b2[1], b3[0], b3[1], d4[0], d4[1], d4[2], d4[3],
            d4[4], d4[5], d4[6], d4[7],
        ],
    }
}

#[cfg(windows)]
const CLSID_FACTORY: Guid = make_iid(
    0xd630_d04c,
    0x1434,
    0x4bf8,
    [0x88, 0x01, 0xe2, 0xac, 0x1f, 0x56, 0xc6, 0xba],
);
#[cfg(windows)]
const IID_FACTORY: Guid = make_iid(
    0x78de_eb84,
    0x98c9,
    0x434a,
    [0xb7, 0xe5, 0x7a, 0xac, 0xc2, 0x98, 0x83, 0x99],
);
const IID_CONFIG: Guid = make_iid(
    0x267e_9866,
    0xfb40,
    0x4bfb,
    [0x8b, 0xf8, 0x96, 0xea, 0x3f, 0x7d, 0xa3, 0x6e],
);
const IID_CALLBACK: Guid = make_iid(
    0xe9f9_8fac,
    0x33db,
    0x4a65,
    [0xbb, 0x94, 0x8a, 0x82, 0xb0, 0x27, 0xae, 0xd0],
);
const IID_UNKNOWN: Guid = make_iid(
    0x0000_0000,
    0x0000,
    0x0000,
    [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
);

#[cfg(windows)]
fn ref_iid(g: &Guid) -> RefIid {
    g as *const Guid
}

#[cfg(not(windows))]
fn ref_iid(g: &Guid) -> RefIid {
    *g
}

#[cfg(windows)]
fn iid_eq(a: RefIid, b: &Guid) -> bool {
    if a.is_null() {
        return false;
    }
    // SAFETY: valid COM REFIID pointer passed by SDK callback QueryInterface.
    let g = unsafe { *a };
    g.d1 == b.d1 && g.d2 == b.d2 && g.d3 == b.d3 && g.d4 == b.d4
}

#[cfg(not(windows))]
fn iid_eq(a: RefIid, b: &Guid) -> bool {
    a == *b
}

#[cfg(windows)]
type RawStr = *mut u16;
#[cfg(target_os = "macos")]
type RawStr = *const c_void;
#[cfg(not(any(windows, target_os = "macos")))]
type RawStr = *const std::ffi::c_char;

#[cfg(windows)]
const fn null_raw_str() -> RawStr {
    ptr::null_mut()
}
#[cfg(not(windows))]
const fn null_raw_str() -> RawStr {
    ptr::null()
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct RawVariant {
    vt: u16,
    _r1: u16,
    _r2: u16,
    _r3: u16,
    data: [u64; 2],
}

#[cfg(not(windows))]
#[repr(C)]
struct RawVariant {
    vt: u32,
    _pad: u32,
    data: [u64; 2],
}

#[cfg(windows)]
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, co_init: u32) -> i32;
    fn CoCreateInstance(
        rclsid: *const Guid,
        outer: *mut c_void,
        cls_ctx: u32,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SysAllocStringLen(s: *const u16, len: u32) -> *mut u16;
    fn SysFreeString(s: *mut u16);
    fn SysStringLen(s: *mut u16) -> u32;
    fn VariantInit(v: *mut RawVariant);
    fn VariantClear(v: *mut RawVariant) -> i32;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external: u8,
    ) -> *const c_void;
    fn CFStringGetCString(
        s: *const c_void,
        buf: *mut std::ffi::c_char,
        buf_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFStringGetLength(s: *const c_void) -> isize;
    fn CFRelease(cf: *const c_void);
}

#[cfg(target_os = "macos")]
const CF_UTF8: u32 = 0x0800_0100;

struct OwnedRawStr(RawStr);

impl OwnedRawStr {
    fn new(s: &str) -> Self {
        #[cfg(windows)]
        {
            let wide: Vec<u16> = s.encode_utf16().collect();
            // SAFETY: allocates a Windows BSTR from a valid UTF-16 slice.
            let ptr = unsafe { SysAllocStringLen(wide.as_ptr(), wide.len() as u32) };
            Self(ptr)
        }
        #[cfg(target_os = "macos")]
        {
            let bytes = s.as_bytes();
            // SAFETY: creates an immutable CFString from valid UTF-8 bytes.
            let ptr = unsafe {
                CFStringCreateWithBytes(
                    ptr::null(),
                    bytes.as_ptr(),
                    bytes.len() as isize,
                    CF_UTF8,
                    0,
                )
            };
            Self(ptr)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            let c = std::ffi::CString::new(s).unwrap_or_default();
            Self(c.into_raw().cast_const())
        }
    }

    fn as_raw(&self) -> RawStr {
        self.0
    }
}

impl Drop for OwnedRawStr {
    fn drop(&mut self) {
        if self.0.is_null() {
            return;
        }
        #[cfg(windows)]
        // SAFETY: frees a BSTR allocated by SysAllocStringLen.
        unsafe {
            SysFreeString(self.0);
        }
        #[cfg(target_os = "macos")]
        // SAFETY: releases a CFString created by CFStringCreateWithBytes.
        unsafe {
            CFRelease(self.0);
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        // SAFETY: reclaims a CString allocated by CString::into_raw.
        unsafe {
            let _ = std::ffi::CString::from_raw(self.0.cast_mut());
        }
    }
}

fn take_sdk_str(raw: RawStr) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    #[cfg(windows)]
    {
        // SAFETY: reads and frees a BSTR returned by the SDK.
        let s = unsafe {
            let len = SysStringLen(raw) as usize;
            let slice = std::slice::from_raw_parts(raw, len);
            let out = String::from_utf16_lossy(slice);
            SysFreeString(raw);
            out
        };
        Some(s)
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: converts and releases a CFString returned by the SDK.
        let s = unsafe {
            let max = CFStringGetLength(raw) * 4 + 8;
            let mut buf = vec![0u8; max as usize];
            let ok = CFStringGetCString(raw, buf.as_mut_ptr().cast(), max, CF_UTF8);
            CFRelease(raw);
            if ok != 0 {
                std::ffi::CStr::from_ptr(buf.as_ptr().cast())
                    .to_string_lossy()
                    .into_owned()
            } else {
                String::new()
            }
        };
        (!s.is_empty()).then_some(s)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        // SAFETY: reads and frees a malloc'd UTF-8 string returned by the SDK on Linux.
        let s = unsafe {
            let out = std::ffi::CStr::from_ptr(raw).to_string_lossy().into_owned();
            libc::free(raw.cast_mut().cast());
            out
        };
        Some(s)
    }
}

impl RawVariant {
    fn empty() -> Self {
        #[cfg(windows)]
        {
            let mut v = Self {
                data: [0; 2],
                ..Self::default()
            };
            // SAFETY: initializes a stack-allocated Windows VARIANT.
            unsafe { VariantInit(&mut v) };
            v
        }
        #[cfg(not(windows))]
        {
            Self {
                vt: 0,
                _pad: 0,
                data: [0; 2],
            }
        }
    }

    fn from_u16(val: u16) -> Self {
        let mut v = Self::empty();
        #[cfg(windows)]
        {
            v.vt = VT_UI2 as u16;
        }
        #[cfg(not(windows))]
        {
            v.vt = VT_UI2;
        }
        v.data[0] = u64::from(val);
        v
    }

    fn from_i16(val: i16) -> Self {
        let mut v = Self::empty();
        #[cfg(windows)]
        {
            v.vt = VT_I2 as u16;
        }
        #[cfg(not(windows))]
        {
            v.vt = VT_I2;
        }
        v.data[0] = u64::from(val as u16);
        v
    }

    fn from_u32(val: u32) -> Self {
        let mut v = Self::empty();
        #[cfg(windows)]
        {
            v.vt = VT_UI4 as u16;
        }
        #[cfg(not(windows))]
        {
            v.vt = VT_UI4;
        }
        v.data[0] = u64::from(val);
        v
    }

    fn from_f32(val: f32) -> Self {
        let mut v = Self::empty();
        #[cfg(windows)]
        {
            v.vt = VT_R4 as u16;
        }
        #[cfg(not(windows))]
        {
            v.vt = VT_R4;
        }
        v.data[0] = u64::from(val.to_bits());
        v
    }

    fn from_str(s: &str) -> Self {
        let mut v = Self::empty();
        #[cfg(any(windows, target_os = "macos"))]
        let raw = {
            let owned = OwnedRawStr::new(s);
            let p = owned.0;
            std::mem::forget(owned);
            p
        };
        #[cfg(not(any(windows, target_os = "macos")))]
        let raw: RawStr = {
            let bytes = s.as_bytes();
            let len = bytes.len();
            // SAFETY: allocates a NUL-terminated C string via libc::malloc matching libc::free in Drop.
            unsafe {
                let p = libc::malloc(len + 1) as *mut u8;
                if p.is_null() {
                    ptr::null()
                } else {
                    ptr::copy_nonoverlapping(bytes.as_ptr(), p, len);
                    *p.add(len) = 0;
                    p.cast::<std::ffi::c_char>().cast_const()
                }
            }
        };
        #[cfg(windows)]
        {
            v.vt = VT_BSTR as u16;
        }
        #[cfg(not(windows))]
        {
            v.vt = VT_BSTR;
        }
        v.data[0] = raw as usize as u64;
        v
    }

    fn vt_code(&self) -> u32 {
        #[cfg(windows)]
        {
            u32::from(self.vt)
        }
        #[cfg(not(windows))]
        {
            self.vt
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self.vt_code() {
            VT_I2 => Some(f64::from(self.data[0] as u16 as i16)),
            VT_I4 => Some(f64::from(self.data[0] as u32 as i32)),
            VT_UI2 => Some(f64::from(self.data[0] as u16)),
            VT_UI4 => Some(f64::from(self.data[0] as u32)),
            VT_R4 => Some(f64::from(f32::from_bits(self.data[0] as u32))),
            VT_R8 => Some(f64::from_bits(self.data[0])),
            _ => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        match self.vt_code() {
            VT_UI2 => Some(u32::from(self.data[0] as u16)),
            VT_UI4 => Some(self.data[0] as u32),
            VT_I2 => u32::try_from(self.data[0] as u16 as i16).ok(),
            VT_I4 => u32::try_from(self.data[0] as u32 as i32).ok(),
            _ => None,
        }
    }

    fn as_string(&self) -> Option<String> {
        if self.vt_code() != VT_BSTR {
            return None;
        }
        let raw = self.data[0] as usize as RawStr;
        if raw.is_null() {
            return None;
        }
        #[cfg(windows)]
        {
            // SAFETY: reads BSTR contents without freeing (Drop clears the VARIANT).
            let s = unsafe {
                let len = SysStringLen(raw) as usize;
                let slice = std::slice::from_raw_parts(raw, len);
                String::from_utf16_lossy(slice)
            };
            Some(s)
        }
        #[cfg(target_os = "macos")]
        {
            // SAFETY: reads CFString contents without releasing (Drop releases it).
            let s = unsafe {
                let max = CFStringGetLength(raw) * 4 + 8;
                let mut buf = vec![0u8; max as usize];
                let ok = CFStringGetCString(raw, buf.as_mut_ptr().cast(), max, CF_UTF8);
                if ok != 0 {
                    std::ffi::CStr::from_ptr(buf.as_ptr().cast())
                        .to_string_lossy()
                        .into_owned()
                } else {
                    String::new()
                }
            };
            (!s.is_empty()).then_some(s)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            // SAFETY: reads UTF-8 string without freeing.
            let s = unsafe { std::ffi::CStr::from_ptr(raw).to_string_lossy().into_owned() };
            Some(s)
        }
    }
}

impl Drop for RawVariant {
    fn drop(&mut self) {
        #[cfg(windows)]
        // SAFETY: clears a valid Windows VARIANT.
        unsafe {
            VariantClear(self);
        }
        #[cfg(target_os = "macos")]
        {
            if self.vt_code() == VT_BSTR {
                let raw = self.data[0] as usize as RawStr;
                if !raw.is_null() {
                    // SAFETY: releases CFString stored in this variant.
                    unsafe { CFRelease(raw) };
                }
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            if self.vt_code() == VT_BSTR {
                let raw = self.data[0] as usize as RawStr;
                if !raw.is_null() {
                    // SAFETY: frees string stored in this variant.
                    unsafe { libc::free(raw.cast_mut().cast()) };
                }
            }
        }
    }
}

#[repr(C)]
struct ComObject {
    vtable: *const *const c_void,
}

#[inline]
unsafe fn vslot<T: Copy>(obj: *mut c_void, slot: usize) -> T {
    // SAFETY: reads a COM vtable function pointer at a verified slot index.
    unsafe {
        let vt = (*(obj as *const ComObject)).vtable;
        let ptr = *vt.add(slot);
        std::mem::transmute_copy(&ptr)
    }
}

unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    // SAFETY: slot 2 is IUnknown::Release on every COM object.
    unsafe {
        let f: extern "system" fn(*mut c_void) -> u32 = vslot(obj, 2);
        f(obj);
    }
}

unsafe fn com_query(obj: *mut c_void, iid: &Guid) -> *mut c_void {
    if obj.is_null() {
        return ptr::null_mut();
    }
    let mut out: *mut c_void = ptr::null_mut();
    // SAFETY: slot 0 is IUnknown::QueryInterface on every COM object.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, RefIid, *mut *mut c_void) -> i32 = vslot(obj, 0);
        f(obj, ref_iid(iid), &mut out)
    };
    if hr >= 0 { out } else { ptr::null_mut() }
}

struct ComPtr(*mut c_void);

impl ComPtr {
    fn from_raw(p: *mut c_void) -> Option<Self> {
        (!p.is_null()).then_some(Self(p))
    }

    fn as_ptr(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        // SAFETY: releases owned COM interface pointer.
        unsafe { com_release(self.0) };
    }
}

struct SdkHandle {
    _lib: Option<libloading::Library>,
    create_factory: Option<unsafe extern "system" fn() -> *mut c_void>,
    #[cfg(not(windows))]
    create_factory_from_path: Option<unsafe extern "system" fn(RawStr) -> *mut c_void>,
    #[cfg(not(windows))]
    lib_dir: Option<PathBuf>,
}

// SAFETY: loaded dynamic library handle and symbol pointers are immutable and thread-safe.
unsafe impl Send for SdkHandle {}
// SAFETY: loaded dynamic library handle and symbol pointers are immutable and thread-safe.
unsafe impl Sync for SdkHandle {}

fn load_sdk() -> Result<SdkHandle> {
    let configured = configured_sdk_path()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let env_val = std::env::var("VIDCUT_BRAW_SDK").ok();
    let candidates = sdk_search_candidates(&configured, env_val.as_deref());

    for path in &candidates {
        // SAFETY: loading a verified Blackmagic RAW SDK shared library.
        if let Ok(lib) = unsafe { libloading::Library::new(path) } {
            #[cfg(windows)]
            {
                // SAFETY: looking up official SDK factory export symbol.
                let sym = unsafe {
                    lib.get::<unsafe extern "system" fn() -> *mut c_void>(
                        b"CreateBlackmagicRawFactoryInstance\0",
                    )
                };
                if let Ok(f) = sym {
                    return Ok(SdkHandle {
                        create_factory: Some(*f),
                        _lib: Some(lib),
                    });
                }
            }
            #[cfg(not(windows))]
            {
                // SAFETY: looking up official SDK factory export symbols.
                let from_path = unsafe {
                    lib.get::<unsafe extern "system" fn(RawStr) -> *mut c_void>(
                        b"CreateBlackmagicRawFactoryInstanceFromPath\0",
                    )
                }
                .ok()
                .map(|s| *s);
                // SAFETY: looking up official SDK factory export symbol.
                let plain = unsafe {
                    lib.get::<unsafe extern "system" fn() -> *mut c_void>(
                        b"CreateBlackmagicRawFactoryInstance\0",
                    )
                }
                .ok()
                .map(|s| *s);
                if from_path.is_some() || plain.is_some() {
                    return Ok(SdkHandle {
                        create_factory: plain,
                        create_factory_from_path: from_path,
                        lib_dir: path.parent().map(Path::to_path_buf),
                        _lib: Some(lib),
                    });
                }
            }
        }
    }

    #[cfg(windows)]
    {
        if create_factory_via_com().is_some() {
            return Ok(SdkHandle {
                _lib: None,
                create_factory: None,
            });
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    {
        // SAFETY: attempting standard dynamic linker search for libBlackmagicRawAPI.so.
        if let Ok(lib) = unsafe { libloading::Library::new("libBlackmagicRawAPI.so") } {
            // SAFETY: looking up official SDK factory export symbol.
            if let Ok(f) = unsafe {
                lib.get::<unsafe extern "system" fn() -> *mut c_void>(
                    b"CreateBlackmagicRawFactoryInstance\0",
                )
            } {
                return Ok(SdkHandle {
                    create_factory: Some(*f),
                    create_factory_from_path: None,
                    lib_dir: None,
                    _lib: Some(lib),
                });
            }
        }
    }

    Err(Error::Invalid(SDK_MISSING_MSG.into()))
}

#[cfg(windows)]
fn ensure_com_init() {
    // SAFETY: initializes COM on the current thread (multithreaded apartment).
    unsafe {
        let _ = CoInitializeEx(ptr::null_mut(), 0);
    }
}

#[cfg(windows)]
fn create_factory_via_com() -> Option<ComPtr> {
    ensure_com_init();
    let mut ptr: *mut c_void = ptr::null_mut();
    // SAFETY: instantiates registered CBlackmagicRawFactory COM class if installed.
    let hr =
        unsafe { CoCreateInstance(&CLSID_FACTORY, ptr::null_mut(), 1, &IID_FACTORY, &mut ptr) };
    if hr >= 0 { ComPtr::from_raw(ptr) } else { None }
}

impl SdkHandle {
    fn create_factory(&self) -> Result<ComPtr> {
        #[cfg(windows)]
        ensure_com_init();

        #[cfg(not(windows))]
        if let (Some(f), Some(dir)) = (self.create_factory_from_path, &self.lib_dir) {
            let s = OwnedRawStr::new(&dir.to_string_lossy());
            // SAFETY: calls official SDK factory constructor with directory path.
            let p = unsafe { f(s.as_raw()) };
            if let Some(c) = ComPtr::from_raw(p) {
                return Ok(c);
            }
        }

        if let Some(f) = self.create_factory {
            // SAFETY: calls official SDK factory constructor.
            let p = unsafe { f() };
            if let Some(c) = ComPtr::from_raw(p) {
                return Ok(c);
            }
        }

        #[cfg(windows)]
        if let Some(c) = create_factory_via_com() {
            return Ok(c);
        }

        Err(Error::Invalid(SDK_MISSING_MSG.into()))
    }
}

fn create_codec(factory: &ComPtr) -> Result<ComPtr> {
    let mut codec_ptr: *mut c_void = ptr::null_mut();
    // SAFETY: slot 3 of IBlackmagicRawFactory is CreateCodec.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            vslot(factory.as_ptr(), 3);
        f(factory.as_ptr(), &mut codec_ptr)
    };
    let codec = ComPtr::from_raw(codec_ptr)
        .filter(|_| hr >= 0)
        .ok_or_else(|| {
            Error::Invalid(format!(
                "Blackmagic RAW CreateCodec failed (0x{:08x})",
                hr as u32
            ))
        })?;

    // SAFETY: queries IBlackmagicRawConfiguration from codec and selects host CPU buffer pipeline.
    if let Some(cfg) = ComPtr::from_raw(unsafe { com_query(codec.as_ptr(), &IID_CONFIG) }) {
        // SAFETY: slot 3 of IBlackmagicRawConfiguration is SetPipeline.
        unsafe {
            let f: extern "system" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> i32 =
                vslot(cfg.as_ptr(), 3);
            let _ = f(cfg.as_ptr(), PIPELINE_CPU, ptr::null_mut(), ptr::null_mut());
        }
    }
    Ok(codec)
}

fn open_clip(codec: &ComPtr, path: &Path) -> Result<ComPtr> {
    let path_str = OwnedRawStr::new(&path.to_string_lossy());
    let mut clip_ptr: *mut c_void = ptr::null_mut();
    // SAFETY: slot 3 of IBlackmagicRaw is OpenClip.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, RawStr, *mut *mut c_void) -> i32 =
            vslot(codec.as_ptr(), 3);
        f(codec.as_ptr(), path_str.as_raw(), &mut clip_ptr)
    };
    ComPtr::from_raw(clip_ptr)
        .filter(|_| hr >= 0)
        .ok_or_else(|| {
            Error::Invalid(format!(
                "could not open Blackmagic RAW clip {} (0x{:08x})",
                path.display(),
                hr as u32
            ))
        })
}

fn read_clip_attr(attrs: &ComPtr, attr: u32) -> Option<RawVariant> {
    let mut var = RawVariant::empty();
    // SAFETY: slot 3 of IBlackmagicRawClipProcessingAttributes is GetClipAttribute.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, u32, *mut RawVariant) -> i32 =
            vslot(attrs.as_ptr(), 3);
        f(attrs.as_ptr(), attr, &mut var)
    };
    (hr >= 0).then_some(var)
}

fn write_clip_attr(attrs: &ComPtr, attr: u32, val: &RawVariant) {
    // SAFETY: slot 4 of IBlackmagicRawClipProcessingAttributes is SetClipAttribute.
    unsafe {
        let f: extern "system" fn(*mut c_void, u32, *const RawVariant) -> i32 =
            vslot(attrs.as_ptr(), 4);
        let _ = f(attrs.as_ptr(), attr, val as *const RawVariant);
    }
}

fn read_frame_attr(attrs: &ComPtr, attr: u32) -> Option<RawVariant> {
    let mut var = RawVariant::empty();
    // SAFETY: slot 3 of IBlackmagicRawFrameProcessingAttributes is GetFrameAttribute.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, u32, *mut RawVariant) -> i32 =
            vslot(attrs.as_ptr(), 3);
        f(attrs.as_ptr(), attr, &mut var)
    };
    (hr >= 0).then_some(var)
}

fn write_frame_attr(attrs: &ComPtr, attr: u32, val: &RawVariant) {
    // SAFETY: slot 4 of IBlackmagicRawFrameProcessingAttributes is SetFrameAttribute.
    unsafe {
        let f: extern "system" fn(*mut c_void, u32, *const RawVariant) -> i32 =
            vslot(attrs.as_ptr(), 4);
        let _ = f(attrs.as_ptr(), attr, val as *const RawVariant);
    }
}

fn apply_braw_clip_attrs(attrs: &ComPtr, s: &BrawSettings) {
    if let Some(generation) = s.color_science.generation() {
        write_clip_attr(
            attrs,
            CLIP_ATTR_COLOR_SCIENCE_GEN,
            &RawVariant::from_u16(generation),
        );
    }
    write_clip_attr(
        attrs,
        CLIP_ATTR_GAMUT,
        &RawVariant::from_str(s.color_space.sdk_name()),
    );
    write_clip_attr(
        attrs,
        CLIP_ATTR_GAMMA,
        &RawVariant::from_str(s.gamma.sdk_name()),
    );
    write_clip_attr(
        attrs,
        CLIP_ATTR_HIGHLIGHT_RECOVERY,
        &RawVariant::from_u16(u16::from(s.highlight_recovery)),
    );
    write_clip_attr(
        attrs,
        CLIP_ATTR_GAMUT_COMPRESSION,
        &RawVariant::from_u16(u16::from(s.gamut_compression)),
    );
    write_clip_attr(
        attrs,
        CLIP_ATTR_POST_3D_LUT_MODE,
        &RawVariant::from_str(s.lut_source.sdk_mode(s.apply_lut)),
    );
    if s.gamma.is_custom() {
        write_clip_attr(
            attrs,
            CLIP_ATTR_TONE_SATURATION,
            &RawVariant::from_f32(s.saturation as f32),
        );
        write_clip_attr(
            attrs,
            CLIP_ATTR_TONE_CONTRAST,
            &RawVariant::from_f32(s.contrast as f32),
        );
        write_clip_attr(
            attrs,
            CLIP_ATTR_TONE_MIDPOINT,
            &RawVariant::from_f32(s.midpoint as f32),
        );
        write_clip_attr(
            attrs,
            CLIP_ATTR_TONE_HIGHLIGHTS,
            &RawVariant::from_f32(s.highlight_rolloff as f32),
        );
        write_clip_attr(
            attrs,
            CLIP_ATTR_TONE_SHADOWS,
            &RawVariant::from_f32(s.shadow_rolloff as f32),
        );
        write_clip_attr(
            attrs,
            CLIP_ATTR_TONE_WHITE,
            &RawVariant::from_f32(s.white_level as f32),
        );
        write_clip_attr(
            attrs,
            CLIP_ATTR_TONE_BLACK,
            &RawVariant::from_f32(s.black_level as f32),
        );
        write_clip_attr(
            attrs,
            CLIP_ATTR_TONE_VIDEO_BLACK,
            &RawVariant::from_u16(u16::from(s.use_video_black_level)),
        );
    }
}

fn apply_braw_frame_attrs(attrs: &ComPtr, s: &BrawSettings) {
    if let Some(iso) = s.iso {
        write_frame_attr(attrs, FRAME_ATTR_ISO, &RawVariant::from_u32(iso));
    }
    write_frame_attr(
        attrs,
        FRAME_ATTR_EXPOSURE,
        &RawVariant::from_f32(s.exposure as f32),
    );
    if s.white_balance != WhiteBalancePreset::AsShot {
        write_frame_attr(
            attrs,
            FRAME_ATTR_KELVIN,
            &RawVariant::from_u32(s.color_temp.round() as u32),
        );
        write_frame_attr(
            attrs,
            FRAME_ATTR_TINT,
            &RawVariant::from_i16(s.tint.round() as i16),
        );
    }
}

#[derive(Default)]
struct DecodeState {
    clip: *mut c_void,
    quality: RawDecodeQuality,
    settings: Option<BrawSettings>,
    probe_only: bool,
    probed_iso: Option<u32>,
    probed_kelvin: Option<f64>,
    probed_tint: Option<f64>,
    probed_exposure: Option<f64>,
    frame: Option<frame::Video>,
    error: Option<String>,
}

#[repr(C)]
struct CallbackVtbl {
    query_interface: extern "system" fn(*mut c_void, RefIid, *mut *mut c_void) -> i32,
    add_ref: extern "system" fn(*mut c_void) -> u32,
    release: extern "system" fn(*mut c_void) -> u32,
    read_complete: extern "system" fn(*mut c_void, *mut c_void, i32, *mut c_void),
    read_audio_complete: extern "system" fn(*mut c_void, *mut c_void, i32, *mut c_void),
    decode_complete: extern "system" fn(*mut c_void, *mut c_void, i32),
    process_complete: extern "system" fn(*mut c_void, *mut c_void, i32, *mut c_void),
    trim_progress: extern "system" fn(*mut c_void, *mut c_void, f32),
    trim_complete: extern "system" fn(*mut c_void, *mut c_void, i32),
    sidecar_warning: extern "system" fn(*mut c_void, *mut c_void, RawStr, u32, RawStr),
    sidecar_error: extern "system" fn(*mut c_void, *mut c_void, RawStr, u32, RawStr),
    prepare_complete: extern "system" fn(*mut c_void, *mut c_void, i32),
}

#[repr(C)]
struct SyncCallback {
    vtable: *const CallbackVtbl,
}

static CALLBACK_VTBL: CallbackVtbl = CallbackVtbl {
    query_interface: cb_query_interface,
    add_ref: cb_add_ref,
    release: cb_release,
    read_complete: cb_read_complete,
    read_audio_complete: cb_read_audio_complete,
    decode_complete: cb_decode_complete,
    process_complete: cb_process_complete,
    trim_progress: cb_trim_progress,
    trim_complete: cb_trim_complete,
    sidecar_warning: cb_sidecar_warning,
    sidecar_error: cb_sidecar_error,
    prepare_complete: cb_prepare_complete,
};

extern "system" fn cb_query_interface(
    this: *mut c_void,
    iid: RefIid,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return -2147467261;
    }
    if iid_eq(iid, &IID_UNKNOWN) || iid_eq(iid, &IID_CALLBACK) {
        // SAFETY: writes valid interface pointer to non-null out parameter.
        unsafe { *out = this };
        0
    } else {
        // SAFETY: writes null on unsupported interface query.
        unsafe { *out = ptr::null_mut() };
        -2147467262
    }
}

extern "system" fn cb_add_ref(_this: *mut c_void) -> u32 {
    1
}

extern "system" fn cb_release(_this: *mut c_void) -> u32 {
    1
}

extern "system" fn cb_read_complete(
    _this: *mut c_void,
    job: *mut c_void,
    result: i32,
    raw_frame: *mut c_void,
) {
    let mut ud: *mut c_void = ptr::null_mut();
    // SAFETY: slot 6 of IBlackmagicRawJob is GetUserData.
    unsafe {
        let f: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = vslot(job, 6);
        let _ = f(job, &mut ud);
    }
    if ud.is_null() {
        return;
    }
    // SAFETY: ud points to DecodeState owned by the synchronous decode call waiting on FlushJobs.
    let state = unsafe { &mut *(ud as *mut DecodeState) };
    if result < 0 || raw_frame.is_null() {
        state.error = Some(format!(
            "Blackmagic RAW frame read failed (0x{:08x})",
            result as u32
        ));
        return;
    }

    let mut frame_attrs_ptr: *mut c_void = ptr::null_mut();
    // SAFETY: slot 8 of IBlackmagicRawFrame is CloneFrameProcessingAttributes.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = vslot(raw_frame, 8);
        f(raw_frame, &mut frame_attrs_ptr)
    };
    let frame_attrs = ComPtr::from_raw(frame_attrs_ptr).filter(|_| hr >= 0);

    if state.probe_only {
        if let Some(fa) = &frame_attrs {
            state.probed_iso = read_frame_attr(fa, FRAME_ATTR_ISO).and_then(|v| v.as_u32());
            state.probed_kelvin = read_frame_attr(fa, FRAME_ATTR_KELVIN).and_then(|v| v.as_f64());
            state.probed_tint = read_frame_attr(fa, FRAME_ATTR_TINT).and_then(|v| v.as_f64());
            state.probed_exposure =
                read_frame_attr(fa, FRAME_ATTR_EXPOSURE).and_then(|v| v.as_f64());
        }
        return;
    }

    // SAFETY: slot 9 of IBlackmagicRawFrame is SetResolutionScale.
    unsafe {
        let f: extern "system" fn(*mut c_void, u32) -> i32 = vslot(raw_frame, 9);
        let _ = f(raw_frame, resolution_scale_fourcc(state.quality));
    }
    // SAFETY: slot 11 of IBlackmagicRawFrame is SetResourceFormat.
    unsafe {
        let f: extern "system" fn(*mut c_void, u32) -> i32 = vslot(raw_frame, 11);
        let _ = f(raw_frame, FMT_RGBAF32);
    }

    let mut clip_attrs_ptr: *mut c_void = ptr::null_mut();
    // SAFETY: slot 12 of IBlackmagicRawClip is CloneClipProcessingAttributes.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = vslot(state.clip, 12);
        f(state.clip, &mut clip_attrs_ptr)
    };
    let clip_attrs = ComPtr::from_raw(clip_attrs_ptr).filter(|_| hr >= 0);

    if let Some(s) = &state.settings {
        if let Some(ca) = &clip_attrs {
            apply_braw_clip_attrs(ca, s);
        }
        if let Some(fa) = &frame_attrs {
            apply_braw_frame_attrs(fa, s);
        }
    }

    let mut proc_job_ptr: *mut c_void = ptr::null_mut();
    let ca_raw = clip_attrs.as_ref().map_or(ptr::null_mut(), ComPtr::as_ptr);
    let fa_raw = frame_attrs.as_ref().map_or(ptr::null_mut(), ComPtr::as_ptr);
    // SAFETY: slot 14 of IBlackmagicRawFrame is CreateJobDecodeAndProcessFrame.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, *mut c_void, *mut c_void, *mut *mut c_void) -> i32 =
            vslot(raw_frame, 14);
        f(raw_frame, ca_raw, fa_raw, &mut proc_job_ptr)
    };
    let Some(proc_job) = ComPtr::from_raw(proc_job_ptr).filter(|_| hr >= 0) else {
        state.error = Some(format!(
            "Blackmagic RAW CreateJobDecodeAndProcessFrame failed (0x{:08x})",
            hr as u32
        ));
        return;
    };
    // SAFETY: slot 5 of IBlackmagicRawJob is SetUserData, slot 3 is Submit.
    unsafe {
        let set_ud: extern "system" fn(*mut c_void, *mut c_void) -> i32 =
            vslot(proc_job.as_ptr(), 5);
        let _ = set_ud(proc_job.as_ptr(), ud);
        let submit: extern "system" fn(*mut c_void) -> i32 = vslot(proc_job.as_ptr(), 3);
        let hr = submit(proc_job.as_ptr());
        if hr < 0 {
            state.error = Some(format!(
                "Blackmagic RAW process job submit failed (0x{:08x})",
                hr as u32
            ));
        }
    }
}

extern "system" fn cb_read_audio_complete(
    _this: *mut c_void,
    _job: *mut c_void,
    _result: i32,
    _audio: *mut c_void,
) {
}

extern "system" fn cb_decode_complete(_this: *mut c_void, _job: *mut c_void, _result: i32) {}

pub(crate) fn write_sidecar(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", parent.display())))?;
    }
    vidcut_system::temp::write(path, bytes)
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", path.display())))
}

pub fn write_braw_sidecar(path: &Path, settings: &BrawSettings) -> vidcut_base::Result<()> {
    let bytes = format_braw_sidecar(settings)?;
    write_sidecar(path, &bytes)
        .map_err(|e| vidcut_base::Error::new(vidcut_base::ErrorCode::Export, e.to_string()))
}

pub fn read_braw_sidecar(path: &Path, base: &BrawSettings) -> vidcut_base::Result<BrawSettings> {
    let bytes = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            vidcut_base::Error::not_found(format!("{}: {e}", path.display()))
        }
        _ => vidcut_base::Error::usage(format!("{}: {e}", path.display())),
    })?;
    parse_braw_sidecar(&bytes, base)
}

pub(crate) fn parse_braw_sidecar(
    bytes: &[u8],
    base: &BrawSettings,
) -> vidcut_base::Result<BrawSettings> {
    let val: Value = serde_json::from_slice(bytes)
        .map_err(|e| vidcut_base::Error::media(format!("sidecar JSON is not valid: {e}")))?;
    let Some(obj) = val.as_object() else {
        return Err(vidcut_base::Error::media("sidecar JSON must be an object"));
    };
    let mut out = base.clone();
    if let Some(generation) = obj.get("colorScienceGen").and_then(Value::as_u64)
        && let Some(cs) = RawColorScience::from_generation(generation as u16)
    {
        out.color_science = cs;
    }
    if let Some(gamma) = obj.get("gamma").and_then(Value::as_str)
        && let Some(g) = BrawGamma::from_sdk_name(gamma)
    {
        out.gamma = g;
    }
    if let Some(gamut) = obj.get("gamut").and_then(Value::as_str)
        && let Some(cs) = BrawColorSpace::from_sdk_name(gamut)
    {
        out.color_space = cs;
    }
    if let Some(k) = obj.get("whiteBalanceKelvin").and_then(Value::as_f64) {
        out.color_temp = k.clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end());
        out.white_balance = WhiteBalancePreset::Custom;
    }
    if let Some(t) = obj.get("whiteBalanceTint").and_then(Value::as_f64) {
        out.tint = t.clamp(*TINT_RANGE.start(), *TINT_RANGE.end());
        out.white_balance = WhiteBalancePreset::Custom;
    }
    if let Some(e) = obj.get("exposure").and_then(Value::as_f64) {
        out.exposure = e.clamp(*EXPOSURE_RANGE.start(), *EXPOSURE_RANGE.end());
    }
    if let Some(iso) = obj.get("iso").and_then(Value::as_u64)
        && iso > 0
    {
        out.iso = Some(iso as u32);
    }
    if let Some(v) = sidecar_bool(obj, "highlightRecovery") {
        out.highlight_recovery = v;
    }
    if let Some(v) = sidecar_bool(obj, "gamutCompressionEnable") {
        out.gamut_compression = v;
    }
    if let Some(mode) = obj.get("post3DLUTMode").and_then(Value::as_str) {
        match mode {
            "Disabled" => out.apply_lut = false,
            "Sidecar" => {
                out.apply_lut = true;
                out.lut_source = BrawLutSource::Sidecar;
            }
            "Embedded" => {
                out.apply_lut = true;
                out.lut_source = BrawLutSource::Embedded;
            }
            _ => {}
        }
    }
    if let Some(v) = obj.get("toneCurveSaturation").and_then(Value::as_f64) {
        out.saturation = v.clamp(*BRAW_SATURATION_RANGE.start(), *BRAW_SATURATION_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveContrast").and_then(Value::as_f64) {
        out.contrast = v.clamp(*BRAW_CONTRAST_RANGE.start(), *BRAW_CONTRAST_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveMidpoint").and_then(Value::as_f64) {
        out.midpoint = v.clamp(*BRAW_MIDPOINT_RANGE.start(), *BRAW_MIDPOINT_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveHighlights").and_then(Value::as_f64) {
        out.highlight_rolloff = v.clamp(*BRAW_ROLLOFF_RANGE.start(), *BRAW_ROLLOFF_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveShadows").and_then(Value::as_f64) {
        out.shadow_rolloff = v.clamp(*BRAW_ROLLOFF_RANGE.start(), *BRAW_ROLLOFF_RANGE.end());
    }
    if let Some(v) = obj.get("toneCurveWhiteLevel").and_then(Value::as_f64) {
        out.white_level = v.clamp(
            *BRAW_WHITE_LEVEL_RANGE.start(),
            *BRAW_WHITE_LEVEL_RANGE.end(),
        );
    }
    if let Some(v) = obj.get("toneCurveBlackLevel").and_then(Value::as_f64) {
        out.black_level = v.clamp(
            *BRAW_BLACK_LEVEL_RANGE.start(),
            *BRAW_BLACK_LEVEL_RANGE.end(),
        );
    }
    if let Some(v) = sidecar_bool(obj, "toneCurveVideoBlackLevel") {
        out.use_video_black_level = v;
    }
    Ok(out)
}

pub(crate) fn format_braw_sidecar(settings: &BrawSettings) -> vidcut_base::Result<Vec<u8>> {
    settings.validate()?;
    let mut map = Map::new();
    if let Some(generation) = settings.color_science.generation() {
        map.insert("colorScienceGen".into(), Value::from(generation));
    }
    map.insert("gamma".into(), Value::from(settings.gamma.sdk_name()));
    map.insert("gamut".into(), Value::from(settings.color_space.sdk_name()));
    map.insert(
        "whiteBalanceKelvin".into(),
        Value::from(settings.color_temp.round() as u32),
    );
    map.insert(
        "whiteBalanceTint".into(),
        Value::from(settings.tint.round() as i32),
    );
    map.insert("exposure".into(), Value::from(settings.exposure));
    if let Some(iso) = settings.iso {
        map.insert("iso".into(), Value::from(iso));
    }
    map.insert(
        "highlightRecovery".into(),
        Value::from(u8::from(settings.highlight_recovery)),
    );
    map.insert(
        "gamutCompressionEnable".into(),
        Value::from(u8::from(settings.gamut_compression)),
    );
    map.insert(
        "post3DLUTMode".into(),
        Value::from(settings.lut_source.sdk_mode(settings.apply_lut)),
    );
    if settings.gamma.is_custom() {
        map.insert(
            "toneCurveSaturation".into(),
            Value::from(settings.saturation),
        );
        map.insert("toneCurveContrast".into(), Value::from(settings.contrast));
        map.insert("toneCurveMidpoint".into(), Value::from(settings.midpoint));
        map.insert(
            "toneCurveHighlights".into(),
            Value::from(settings.highlight_rolloff),
        );
        map.insert(
            "toneCurveShadows".into(),
            Value::from(settings.shadow_rolloff),
        );
        map.insert(
            "toneCurveWhiteLevel".into(),
            Value::from(settings.white_level),
        );
        map.insert(
            "toneCurveBlackLevel".into(),
            Value::from(settings.black_level),
        );
        map.insert(
            "toneCurveVideoBlackLevel".into(),
            Value::from(u8::from(settings.use_video_black_level)),
        );
    }
    serde_json::to_vec_pretty(&Value::Object(map))
        .map_err(|e| vidcut_base::Error::media(format!("could not format sidecar JSON: {e}")))
}

fn sidecar_bool(obj: &Map<String, Value>, key: &str) -> Option<bool> {
    let v = obj.get(key)?;
    if let Some(b) = v.as_bool() {
        return Some(b);
    }
    v.as_u64().map(|n| n != 0)
}

extern "system" fn cb_process_complete(
    _this: *mut c_void,
    job: *mut c_void,
    result: i32,
    image: *mut c_void,
) {
    let mut ud: *mut c_void = ptr::null_mut();
    // SAFETY: slot 6 of IBlackmagicRawJob is GetUserData.
    unsafe {
        let f: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = vslot(job, 6);
        let _ = f(job, &mut ud);
    }
    if ud.is_null() {
        return;
    }
    // SAFETY: ud points to DecodeState owned by the synchronous decode call waiting on FlushJobs.
    let state = unsafe { &mut *(ud as *mut DecodeState) };
    if result < 0 || image.is_null() {
        state.error = Some(format!(
            "Blackmagic RAW process failed (0x{:08x})",
            result as u32
        ));
        return;
    }

    let (mut w, mut h, mut res_type, mut size) = (0u32, 0u32, 0u32, 0u32);
    let mut res_ptr: *mut c_void = ptr::null_mut();
    // SAFETY: slots 3, 4, 5, 6, 8 of IBlackmagicRawProcessedImage read dimensions, resource type and host buffer.
    let hr = unsafe {
        let gw: extern "system" fn(*mut c_void, *mut u32) -> i32 = vslot(image, 3);
        let gh: extern "system" fn(*mut c_void, *mut u32) -> i32 = vslot(image, 4);
        let gr: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = vslot(image, 5);
        let gt: extern "system" fn(*mut c_void, *mut u32) -> i32 = vslot(image, 6);
        let gs: extern "system" fn(*mut c_void, *mut u32) -> i32 = vslot(image, 8);
        let r1 = gw(image, &mut w);
        let r2 = gh(image, &mut h);
        let r3 = gr(image, &mut res_ptr);
        let r4 = gt(image, &mut res_type);
        let r5 = gs(image, &mut size);
        r1.min(r2).min(r3).min(r4).min(r5)
    };
    let row_bytes = (w as usize).saturating_mul(16);
    let need = row_bytes.saturating_mul(h as usize);
    if hr < 0
        || res_type != RES_TYPE_CPU
        || res_ptr.is_null()
        || w == 0
        || h == 0
        || (size as usize) < need
    {
        state.error = Some("Blackmagic RAW processed image buffer is invalid".into());
        return;
    }

    let mut out = frame::Video::new(format::Pixel::RGBAF32LE, w, h);
    let dst_stride = out.stride(0);
    let dst = out.data_mut(0);
    // SAFETY: res_ptr points to at least `need` readable bytes of RGBA float32 pixels.
    let src = unsafe { std::slice::from_raw_parts(res_ptr as *const u8, need) };
    for y in 0..h as usize {
        dst[y * dst_stride..y * dst_stride + row_bytes]
            .copy_from_slice(&src[y * row_bytes..(y + 1) * row_bytes]);
    }
    let gamma = state
        .settings
        .as_ref()
        .map(|s| s.gamma)
        .unwrap_or(BrawGamma::BlackmagicDesignFilm);
    let (primaries, transfer) = match gamma {
        BrawGamma::Rec2100Pq => (
            ffi::AVColorPrimaries::AVCOL_PRI_BT2020,
            ffi::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE2084,
        ),
        BrawGamma::Rec2100Hlg => (
            ffi::AVColorPrimaries::AVCOL_PRI_BT2020,
            ffi::AVColorTransferCharacteristic::AVCOL_TRC_ARIB_STD_B67,
        ),
        _ => (
            ffi::AVColorPrimaries::AVCOL_PRI_BT709,
            ffi::AVColorTransferCharacteristic::AVCOL_TRC_BT709,
        ),
    };
    // SAFETY: setting color metadata on a newly allocated frame owned by this function.
    unsafe {
        let f = &mut *out.as_mut_ptr();
        f.color_range = ffi::AVColorRange::AVCOL_RANGE_JPEG;
        f.colorspace = ffi::AVColorSpace::AVCOL_SPC_RGB;
        f.color_primaries = primaries;
        f.color_trc = transfer;
    }
    state.frame = Some(out);
}

extern "system" fn cb_trim_progress(_this: *mut c_void, _job: *mut c_void, _p: f32) {}
extern "system" fn cb_trim_complete(_this: *mut c_void, _job: *mut c_void, _r: i32) {}
extern "system" fn cb_sidecar_warning(
    _this: *mut c_void,
    _clip: *mut c_void,
    _file: RawStr,
    _line: u32,
    _info: RawStr,
) {
}
extern "system" fn cb_sidecar_error(
    _this: *mut c_void,
    _clip: *mut c_void,
    _file: RawStr,
    _line: u32,
    _info: RawStr,
) {
}
extern "system" fn cb_prepare_complete(_this: *mut c_void, _ud: *mut c_void, _r: i32) {}

fn run_read_job(codec: &ComPtr, clip: &ComPtr, index: u64, state: &mut DecodeState) -> Result<()> {
    let mut job_ptr: *mut c_void = ptr::null_mut();
    // SAFETY: slot 18 of IBlackmagicRawClip is CreateJobReadFrame.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, u64, *mut *mut c_void) -> i32 =
            vslot(clip.as_ptr(), 18);
        f(clip.as_ptr(), index, &mut job_ptr)
    };
    let job = ComPtr::from_raw(job_ptr)
        .filter(|_| hr >= 0)
        .ok_or_else(|| {
            Error::Invalid(format!(
                "Blackmagic RAW CreateJobReadFrame failed (0x{:08x})",
                hr as u32
            ))
        })?;
    // SAFETY: sets DecodeState pointer as job user data and submits the job.
    let hr = unsafe {
        let set_ud: extern "system" fn(*mut c_void, *mut c_void) -> i32 = vslot(job.as_ptr(), 5);
        let _ = set_ud(job.as_ptr(), (state as *mut DecodeState).cast());
        let submit: extern "system" fn(*mut c_void) -> i32 = vslot(job.as_ptr(), 3);
        submit(job.as_ptr())
    };
    drop(job);
    if hr < 0 {
        return Err(Error::Invalid(format!(
            "Blackmagic RAW read submit failed (0x{:08x})",
            hr as u32
        )));
    }
    // SAFETY: slot 10 of IBlackmagicRaw is FlushJobs; job has been released so FlushJobs completes.
    unsafe {
        let flush: extern "system" fn(*mut c_void) -> i32 = vslot(codec.as_ptr(), 10);
        let _ = flush(codec.as_ptr());
    }
    if let Some(err) = state.error.take() {
        return Err(Error::Invalid(err));
    }
    Ok(())
}

pub(crate) fn probe_braw(path: &Path) -> Result<(MediaInfo, Option<String>)> {
    let sdk = load_sdk()?;
    let factory = sdk.create_factory()?;
    let mut cb = Box::new(SyncCallback {
        vtable: &CALLBACK_VTBL,
    });
    let codec = create_codec(&factory)?;
    // SAFETY: slot 7 of IBlackmagicRaw is SetCallback; cb is declared before codec so it outlives codec.
    unsafe {
        let f: extern "system" fn(*mut c_void, *mut c_void) -> i32 = vslot(codec.as_ptr(), 7);
        let _ = f(codec.as_ptr(), (cb.as_mut() as *mut SyncCallback).cast());
    }
    let clip = open_clip(&codec, path)?;

    let (mut width, mut height, mut fps_f, mut frames) = (0u32, 0u32, 0.0f32, 0u64);
    let mut cam_raw: RawStr = null_raw_str();
    let mut tc_raw: RawStr = null_raw_str();
    let mut sidecar_attached: i32 = 0;
    // SAFETY: calls verified getters on IBlackmagicRawClip.
    unsafe {
        let gw: extern "system" fn(*mut c_void, *mut u32) -> i32 = vslot(clip.as_ptr(), 3);
        let gh: extern "system" fn(*mut c_void, *mut u32) -> i32 = vslot(clip.as_ptr(), 4);
        let gf: extern "system" fn(*mut c_void, *mut f32) -> i32 = vslot(clip.as_ptr(), 5);
        let gc: extern "system" fn(*mut c_void, *mut u64) -> i32 = vslot(clip.as_ptr(), 6);
        let gt: extern "system" fn(*mut c_void, u64, *mut RawStr) -> i32 = vslot(clip.as_ptr(), 7);
        let gcam: extern "system" fn(*mut c_void, *mut RawStr) -> i32 = vslot(clip.as_ptr(), 11);
        let gsc: extern "system" fn(*mut c_void, *mut i32) -> i32 = vslot(clip.as_ptr(), 15);
        let _ = gw(clip.as_ptr(), &mut width);
        let _ = gh(clip.as_ptr(), &mut height);
        let _ = gf(clip.as_ptr(), &mut fps_f);
        let _ = gc(clip.as_ptr(), &mut frames);
        let _ = gt(clip.as_ptr(), 0, &mut tc_raw);
        let _ = gcam(clip.as_ptr(), &mut cam_raw);
        let _ = gsc(clip.as_ptr(), &mut sidecar_attached);
    }
    if width == 0 || height == 0 {
        return Err(Error::Invalid(format!(
            "Blackmagic RAW clip {} has empty video dimensions",
            path.display()
        )));
    }
    let fps = snap_braw_fps(f64::from(fps_f));
    let duration = if frames > 0 {
        frames as f64 / fps.as_f64()
    } else {
        0.0
    };
    let camera = take_sdk_str(cam_raw);
    let timecode = take_sdk_str(tc_raw);

    let mut braw_default = BrawSettings::default();
    let mut iso_list = Vec::new();
    let mut color_science = None;
    let mut color_space_name = None;
    let mut gamma_name = None;

    let mut clip_attrs_ptr: *mut c_void = ptr::null_mut();
    // SAFETY: slot 12 of IBlackmagicRawClip is CloneClipProcessingAttributes.
    let hr = unsafe {
        let f: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 = vslot(clip.as_ptr(), 12);
        f(clip.as_ptr(), &mut clip_attrs_ptr)
    };
    if let Some(ca) = ComPtr::from_raw(clip_attrs_ptr).filter(|_| hr >= 0) {
        if let Some(g) = read_clip_attr(&ca, CLIP_ATTR_COLOR_SCIENCE_GEN)
            .and_then(|v| v.as_u32())
            .and_then(|n| RawColorScience::from_generation(n as u16))
        {
            color_science = Some(g);
            braw_default.color_science = g;
        }
        if let Some(name) = read_clip_attr(&ca, CLIP_ATTR_GAMUT).and_then(|v| v.as_string()) {
            if let Some(cs) = BrawColorSpace::from_sdk_name(&name) {
                braw_default.color_space = cs;
            }
            color_space_name = Some(name);
        }
        if let Some(name) = read_clip_attr(&ca, CLIP_ATTR_GAMMA).and_then(|v| v.as_string()) {
            if let Some(g) = BrawGamma::from_sdk_name(&name) {
                braw_default.gamma = g;
            }
            gamma_name = Some(name);
        }
        if let Some(v) = read_clip_attr(&ca, CLIP_ATTR_HIGHLIGHT_RECOVERY).and_then(|v| v.as_u32())
        {
            braw_default.highlight_recovery = v != 0;
        }
        if let Some(v) = read_clip_attr(&ca, CLIP_ATTR_GAMUT_COMPRESSION).and_then(|v| v.as_u32()) {
            braw_default.gamut_compression = v != 0;
        }
        let mut count: u32 = 0;
        let mut ro: i32 = 0;
        // SAFETY: slot 7 of IBlackmagicRawClipProcessingAttributes is GetISOList.
        let hr = unsafe {
            let f: extern "system" fn(*mut c_void, *mut u32, *mut u32, *mut i32) -> i32 =
                vslot(ca.as_ptr(), 7);
            f(ca.as_ptr(), ptr::null_mut(), &mut count, &mut ro)
        };
        if hr >= 0 && count > 0 && count <= 64 {
            let mut list = vec![0u32; count as usize];
            // SAFETY: fills caller-allocated ISO array of exact reported count.
            let hr = unsafe {
                let f: extern "system" fn(*mut c_void, *mut u32, *mut u32, *mut i32) -> i32 =
                    vslot(ca.as_ptr(), 7);
                f(ca.as_ptr(), list.as_mut_ptr(), &mut count, &mut ro)
            };
            if hr >= 0 {
                list.truncate(count as usize);
                iso_list = list;
            }
        }
    }

    let mut state = DecodeState {
        clip: clip.as_ptr(),
        quality: RawDecodeQuality::Full,
        probe_only: true,
        ..DecodeState::default()
    };
    if frames > 0 {
        let _ = run_read_job(&codec, &clip, 0, &mut state);
    }

    let mut color_temp = state
        .probed_kelvin
        .unwrap_or(BRAW_DEFAULT_KELVIN)
        .clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end());
    let mut tint = state
        .probed_tint
        .unwrap_or(0.0)
        .clamp(*TINT_RANGE.start(), *TINT_RANGE.end());
    let mut exposure = state
        .probed_exposure
        .unwrap_or(0.0)
        .clamp(*EXPOSURE_RANGE.start(), *EXPOSURE_RANGE.end());
    let mut iso = state.probed_iso;

    braw_default.iso = iso;
    braw_default.exposure = exposure;
    braw_default.color_temp = color_temp;
    braw_default.tint = tint;

    let sc_path = sidecar_path(path);
    let mut sidecar = sidecar_attached != 0 || sc_path.is_file();
    if let Ok(bytes) = std::fs::read(&sc_path)
        && let Ok(parsed) = parse_braw_sidecar(&bytes, &braw_default)
    {
        sidecar = true;
        braw_default = parsed;
        color_temp = braw_default.color_temp;
        tint = braw_default.tint;
        exposure = braw_default.exposure;
        if braw_default.iso.is_some() {
            iso = braw_default.iso;
        }
    }

    let raw_info = RawInfo {
        format: RawFormat::BlackmagicRaw,
        camera,
        color_science,
        color_space: color_space_name,
        gamma: gamma_name,
        iso,
        iso_list,
        exposure,
        color_temp,
        tint,
        sidecar,
        dng_default: None,
        braw_default: Some(braw_default.clone()),
    };

    let video = VideoInfo {
        codec: "braw".into(),
        profile: None,
        level: None,
        width,
        height,
        sar: [1, 1],
        pix_fmt: "rgbaf32le".into(),
        fps,
        vfr: false,
        first_pts: 0.0,
        duration,
        rotation: 0,
        fields: None,
        hdr: braw_default.gamma.hdr(),
        still: false,
        mastering: None,
        light: None,
        hdr10plus: false,
        alpha: false,
        dolby_vision: None,
        raw: Some(raw_info),
    };

    let info = MediaInfo {
        format: "braw".into(),
        duration,
        video: Some(video),
        ..MediaInfo::default()
    };
    // SAFETY: clears callback pointer before COM interfaces drop.
    unsafe {
        let f: extern "system" fn(*mut c_void, *mut c_void) -> i32 = vslot(codec.as_ptr(), 7);
        let _ = f(codec.as_ptr(), ptr::null_mut());
    }
    Ok((info, timecode))
}

fn snap_braw_fps(rate: f64) -> Rational {
    let candidates = [
        (24_000, 1001),
        (24, 1),
        (25, 1),
        (30_000, 1001),
        (30, 1),
        (48, 1),
        (50, 1),
        (60_000, 1001),
        (60, 1),
        (120, 1),
    ];
    let mut best: Option<(f64, i32, i32)> = None;
    for (n, d) in candidates {
        let c = f64::from(n) / f64::from(d);
        let rel = (rate - c).abs() / c;
        if rel < 0.0004 && best.is_none_or(|(b, _, _)| rel < b) {
            best = Some((rel, n, d));
        }
    }
    if let Some((_, n, d)) = best {
        return Rational::new(i64::from(n), i64::from(d)).unwrap_or(Rational::ONE);
    }
    let scaled = (rate.max(1.0) * 1000.0).round() as i64;
    Rational::new(scaled, 1000).unwrap_or_else(|_| Rational::new(24, 1).expect("valid"))
}

pub(crate) struct BrawReader {
    clip: ComPtr,
    codec: ComPtr,
    _cb: Box<SyncCallback>,
    _factory: ComPtr,
    _sdk: SdkHandle,
    fps: Rational,
    frame_count: u64,
    next_index: u64,
    quality: RawDecodeQuality,
    settings: Option<BrawSettings>,
}

impl Drop for BrawReader {
    fn drop(&mut self) {
        // SAFETY: clears callback pointer before COM interfaces and dynamic library drop.
        unsafe {
            let f: extern "system" fn(*mut c_void, *mut c_void) -> i32 =
                vslot(self.codec.as_ptr(), 7);
            let _ = f(self.codec.as_ptr(), ptr::null_mut());
        }
    }
}

// SAFETY: BrawReader owns its SDK codec/clip instances exclusively and is used from one reader thread at a time.
unsafe impl Send for BrawReader {}

impl BrawReader {
    pub(crate) fn open(path: &Path, raw: Option<&ResolvedCameraRaw>) -> Result<Self> {
        let sdk = load_sdk()?;
        let factory = sdk.create_factory()?;
        let codec = create_codec(&factory)?;
        let mut cb = Box::new(SyncCallback {
            vtable: &CALLBACK_VTBL,
        });
        // SAFETY: slot 7 of IBlackmagicRaw is SetCallback; cb is boxed and kept alive inside BrawReader.
        unsafe {
            let f: extern "system" fn(*mut c_void, *mut c_void) -> i32 = vslot(codec.as_ptr(), 7);
            let _ = f(codec.as_ptr(), (cb.as_mut() as *mut SyncCallback).cast());
        }
        let clip = open_clip(&codec, path)?;
        let (mut fps_f, mut frame_count) = (0.0f32, 0u64);
        // SAFETY: calls verified metadata getters on IBlackmagicRawClip.
        unsafe {
            let gf: extern "system" fn(*mut c_void, *mut f32) -> i32 = vslot(clip.as_ptr(), 5);
            let gc: extern "system" fn(*mut c_void, *mut u64) -> i32 = vslot(clip.as_ptr(), 6);
            let _ = gf(clip.as_ptr(), &mut fps_f);
            let _ = gc(clip.as_ptr(), &mut frame_count);
        }
        let (quality, settings) = match raw {
            Some(r) => {
                let s = match &r.params {
                    ResolvedRawParams::BlackmagicRaw(b) => Some(b.clone()),
                    ResolvedRawParams::CinemaDng(_) => None,
                };
                (r.decode_quality, s)
            }
            None => (RawDecodeQuality::Full, None),
        };
        Ok(Self {
            clip,
            codec,
            _cb: cb,
            _factory: factory,
            _sdk: sdk,
            fps: snap_braw_fps(f64::from(fps_f)),
            frame_count,
            next_index: 0,
            quality,
            settings,
        })
    }

    pub(crate) fn fps(&self) -> Rational {
        self.fps
    }

    pub(crate) fn seek(&mut self, seconds: f64) {
        let idx = (seconds.max(0.0) * self.fps.as_f64()).round() as u64;
        self.next_index = idx.min(self.frame_count);
    }

    pub(crate) fn next_frame(&mut self) -> Result<Option<(f64, frame::Video)>> {
        if self.next_index >= self.frame_count {
            return Ok(None);
        }
        let idx = self.next_index;
        self.next_index += 1;
        let mut state = DecodeState {
            clip: self.clip.as_ptr(),
            quality: self.quality,
            settings: self.settings.clone(),
            ..DecodeState::default()
        };
        run_read_job(&self.codec, &self.clip, idx, &mut state)?;
        let Some(mut frame) = state.frame else {
            return Err(Error::Invalid(format!(
                "Blackmagic RAW produced no image for frame {idx}"
            )));
        };
        let pts_sec = idx as f64 / self.fps.as_f64();
        let pts_ticks = idx as i64;
        // SAFETY: sets PTS and duration metadata on frame owned by this reader.
        unsafe {
            let f = &mut *frame.as_mut_ptr();
            f.pts = pts_ticks;
            f.pkt_dts = pts_ticks;
            f.best_effort_timestamp = pts_ticks;
            f.duration = 1;
        }
        Ok(Some((pts_sec, frame)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_braw_extension_and_resolution_fourccs() {
        assert!(is_braw_path(Path::new("/shoot/A001.braw")));
        assert!(is_braw_path(Path::new("/shoot/A001.BRAW")));
        assert!(!is_braw_path(Path::new("/shoot/A001.dng")));
        assert_eq!(resolution_scale_fourcc(RawDecodeQuality::Full), 0x6675_6c6c);
        assert_eq!(resolution_scale_fourcc(RawDecodeQuality::Half), 0x6861_6c66);
        assert_eq!(
            resolution_scale_fourcc(RawDecodeQuality::Quarter),
            0x7172_7472
        );
        assert_eq!(
            resolution_scale_fourcc(RawDecodeQuality::Eighth),
            0x6569_7468
        );
    }

    #[test]
    fn snaps_common_braw_frame_rates() {
        assert_eq!(snap_braw_fps(23.976), Rational::new(24_000, 1001).unwrap());
        assert_eq!(snap_braw_fps(24.0), Rational::new(24, 1).unwrap());
        assert_eq!(snap_braw_fps(29.97), Rational::new(30_000, 1001).unwrap());
        assert_eq!(snap_braw_fps(59.94), Rational::new(60_000, 1001).unwrap());
    }

    #[test]
    fn braw_sidecar_round_trips_custom_tone_curve_and_lut_mode() {
        let s = BrawSettings {
            color_science: RawColorScience::Gen5,
            white_balance: WhiteBalancePreset::Custom,
            color_space: BrawColorSpace::Rec2020,
            gamma: BrawGamma::BlackmagicDesignCustom,
            iso: Some(1600),
            exposure: 0.75,
            color_temp: 4800.0,
            tint: 14.0,
            highlight_recovery: true,
            gamut_compression: true,
            apply_lut: true,
            lut_source: BrawLutSource::Embedded,
            saturation: 1.25,
            contrast: 1.1,
            midpoint: 0.41,
            highlight_rolloff: 1.3,
            shadow_rolloff: 0.9,
            white_level: 1.05,
            black_level: -0.05,
            use_video_black_level: true,
        };
        let json = format_braw_sidecar(&s).unwrap();
        let parsed = parse_braw_sidecar(&json, &BrawSettings::default()).unwrap();
        assert_eq!(parsed, s);
    }
}
