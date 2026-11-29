use std::ptr::NonNull;

use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{CFDictionary, CFRetained};
use objc2_core_media::CMTime;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferPool, kCVPixelBufferHeightKey,
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelFormatType_64RGBAHalf,
    kCVPixelFormatType_TwoComponent16Half, kCVPixelFormatType_TwoComponent32Float,
    kCVReturnSuccess,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSMutableDictionary, NSNumber, NSString};
use objc2_video_toolbox::VTFrameProcessorFrame;

use crate::error::{Error, Result};
use crate::ffmpeg::frame::Video;

const RGHA: u32 = kCVPixelFormatType_64RGBAHalf;
pub(crate) const HALF: [u32; 1] = [RGHA];

pub(crate) fn numbers(list: &NSArray<NSNumber>) -> Vec<u32> {
    (0..list.count())
        .map(|i| list.objectAtIndex(i).unsignedIntValue())
        .collect()
}

pub(crate) fn fourcc(format: u32) -> String {
    format
        .to_be_bytes()
        .iter()
        .map(|b| char::from(*b))
        .collect()
}

pub(crate) fn failed(what: &str, e: Retained<NSError>) -> Error {
    Error::Invalid(format!("{what}: {}", e.localizedDescription()))
}

pub(crate) fn format_in(list: &NSArray<NSNumber>, order: &[u32], what: &str) -> Result<u32> {
    let formats = numbers(list);
    let names: Vec<String> = formats.iter().map(|f| fourcc(*f)).collect();
    crate::debug!("ai", "{what} takes {}", names.join(", "));
    order
        .iter()
        .copied()
        .find(|f| formats.contains(f))
        .ok_or_else(|| {
            let wanted: Vec<String> = order.iter().map(|f| fourcc(*f)).collect();
            Error::Invalid(format!(
                "{what} needs {}, and this Mac lists only {}",
                wanted.join(" or "),
                names.join(", ")
            ))
        })
}

fn create_pool(
    all: &NSMutableDictionary<NSString, AnyObject>,
    what: &str,
) -> Result<CFRetained<CVPixelBufferPool>> {
    // SAFETY: constant keys of CoreVideo, and a CFString is an NSString.
    let (surface, metal) = unsafe {
        (
            &*std::ptr::from_ref(kCVPixelBufferIOSurfacePropertiesKey).cast::<NSString>(),
            &*std::ptr::from_ref(kCVPixelBufferMetalCompatibilityKey).cast::<NSString>(),
        )
    };
    all.insert(surface, NSDictionary::<NSString, AnyObject>::new().as_ref());
    all.insert(metal, NSNumber::new_bool(true).as_ref());
    let dict: &NSDictionary<NSString, AnyObject> = all;
    let attributes = std::ptr::from_ref(dict).cast::<CFDictionary>();
    let mut out: *mut CVPixelBufferPool = std::ptr::null_mut();
    // SAFETY: an NSDictionary is a CFDictionary, and `out` is a valid place for the pool.
    let status = unsafe {
        CVPixelBufferPool::create(None, None, Some(&*attributes), NonNull::from(&mut out))
    };
    if status != kCVReturnSuccess {
        return Err(Error::Invalid(format!(
            "picture buffers for {what}: CoreVideo error {status}"
        )));
    }
    let out = NonNull::new(out)
        .ok_or_else(|| Error::Invalid(format!("no picture buffers for {what}")))?;
    // SAFETY: CVPixelBufferPoolCreate gives the pool with one retain, which this takes.
    Ok(unsafe { CFRetained::from_raw(out) })
}

pub(crate) fn pool(
    (w, h): (u32, u32),
    format: u32,
    attributes: &NSDictionary<NSString, AnyObject>,
    what: &str,
) -> Result<CFRetained<CVPixelBufferPool>> {
    let all = NSMutableDictionary::dictionaryWithDictionary(attributes);
    // SAFETY: constant keys of CoreVideo.
    let keys = unsafe {
        [
            (kCVPixelBufferWidthKey, w),
            (kCVPixelBufferHeightKey, h),
            (kCVPixelBufferPixelFormatTypeKey, format),
        ]
    };
    for (key, value) in keys {
        // SAFETY: a CFString is an NSString.
        let key = unsafe { &*std::ptr::from_ref(key).cast::<NSString>() };
        all.insert(key, NSNumber::new_u32(value).as_ref());
    }
    create_pool(&all, what)
}

pub(crate) fn merged_pool(
    size: (u32, u32),
    format: u32,
    a: &NSDictionary<NSString, AnyObject>,
    b: &NSDictionary<NSString, AnyObject>,
    what: &str,
) -> Result<CFRetained<CVPixelBufferPool>> {
    let all = NSMutableDictionary::dictionaryWithDictionary(a);
    all.addEntriesFromDictionary(b);
    pool(size, format, &all, what)
}

pub(crate) fn pool_from_attributes(
    (w, h): (u32, u32),
    fallback_format: u32,
    attributes: &NSDictionary<NSString, AnyObject>,
    what: &str,
) -> Result<CFRetained<CVPixelBufferPool>> {
    let all = NSMutableDictionary::dictionaryWithDictionary(attributes);
    // SAFETY: constant keys of CoreVideo.
    let (w_key, h_key, fmt_key) = unsafe {
        (
            &*std::ptr::from_ref(kCVPixelBufferWidthKey).cast::<NSString>(),
            &*std::ptr::from_ref(kCVPixelBufferHeightKey).cast::<NSString>(),
            &*std::ptr::from_ref(kCVPixelBufferPixelFormatTypeKey).cast::<NSString>(),
        )
    };
    if all.objectForKey(w_key).is_none() {
        all.insert(w_key, NSNumber::new_u32(w).as_ref());
    }
    if all.objectForKey(h_key).is_none() {
        all.insert(h_key, NSNumber::new_u32(h).as_ref());
    }
    match all.objectForKey(fmt_key) {
        None => all.insert(fmt_key, NSNumber::new_u32(fallback_format).as_ref()),
        Some(obj) => {
            if let Ok(arr) = obj.downcast::<NSArray>() {
                let mut picked = None;
                for i in 0..arr.count() {
                    if let Ok(num) = arr.objectAtIndex(i).downcast::<NSNumber>() {
                        let f = num.unsignedIntValue();
                        if picked.is_none()
                            || f == kCVPixelFormatType_TwoComponent16Half
                            || (f == kCVPixelFormatType_TwoComponent32Float
                                && picked != Some(kCVPixelFormatType_TwoComponent16Half))
                        {
                            picked = Some(f);
                        }
                    }
                }
                if let Some(f) = picked {
                    all.insert(fmt_key, NSNumber::new_u32(f).as_ref());
                }
            }
        }
    }
    create_pool(&all, what)
}

pub(crate) fn buffer(pool: &CVPixelBufferPool, what: &str) -> Result<CFRetained<CVPixelBuffer>> {
    let mut out: *mut CVPixelBuffer = std::ptr::null_mut();
    // SAFETY: a live pool, and `out` is a valid place for the buffer.
    let status =
        unsafe { CVPixelBufferPool::create_pixel_buffer(None, pool, NonNull::from(&mut out)) };
    if status != kCVReturnSuccess {
        return Err(Error::Invalid(format!(
            "a picture buffer for {what}: CoreVideo error {status}"
        )));
    }
    let out =
        NonNull::new(out).ok_or_else(|| Error::Invalid(format!("no picture buffer for {what}")))?;
    // SAFETY: CVPixelBufferPoolCreatePixelBuffer gives the buffer with one retain, which this takes.
    Ok(unsafe { CFRetained::from_raw(out) })
}

pub(crate) fn frame(
    buffer: &CVPixelBuffer,
    time: CMTime,
    what: &str,
) -> Result<Retained<VTFrameProcessorFrame>> {
    // SAFETY: a live pixel buffer and a plain time.
    unsafe {
        VTFrameProcessorFrame::initWithBuffer_presentationTimeStamp(
            VTFrameProcessorFrame::alloc(),
            buffer,
            time,
        )
    }
    .ok_or_else(|| Error::Invalid(format!("{what} refused a picture buffer")))
}

pub(crate) fn pixels<'a>(f: &'a Video, what: &str) -> Result<&'a CVPixelBuffer> {
    // SAFETY: a VideoToolbox frame's `data[3]` is its pixel buffer, alive as long as the frame.
    unsafe { (*f.as_ptr()).data[3].cast::<CVPixelBuffer>().as_ref() }
        .ok_or_else(|| Error::Invalid(format!("{what}: a frame without a pixel buffer")))
}
