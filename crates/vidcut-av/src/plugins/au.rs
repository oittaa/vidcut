use vidcut_core::plugins::{PluginInfo, PluginParamInfo};

#[cfg(not(target_os = "macos"))]
use crate::error::Error;
use crate::error::Result;

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::ptr;

    use vidcut_core::model::PluginFormat;
    use vidcut_core::plugins::{PluginInfo, PluginParamInfo};

    use crate::error::{Error, Result};

    type OSStatus = i32;
    type AudioComponent = *mut c_void;
    type AudioComponentInstance = *mut c_void;
    type AudioUnitPropertyID = u32;
    type AudioUnitScope = u32;
    type AudioUnitElement = u32;
    type AudioUnitParameterID = u32;
    type CFStringRef = *const c_void;
    type CFDataRef = *const c_void;
    type CFPropertyListRef = *const c_void;

    const K_AUDIO_UNIT_TYPE_EFFECT: u32 = u32::from_be_bytes(*b"aufx");
    const K_AUDIO_UNIT_TYPE_MUSIC_EFFECT: u32 = u32::from_be_bytes(*b"aumf");
    const K_AUDIO_UNIT_SCOPE_GLOBAL: u32 = 0;
    const K_AUDIO_UNIT_SCOPE_INPUT: u32 = 1;
    const K_AUDIO_UNIT_SCOPE_OUTPUT: u32 = 2;
    const K_AUDIO_UNIT_PROP_CLASS_INFO: u32 = 0;
    const K_AUDIO_UNIT_PROP_PARAMETER_LIST: u32 = 3;
    const K_AUDIO_UNIT_PROP_PARAMETER_INFO: u32 = 4;
    const K_AUDIO_UNIT_PROP_STREAM_FORMAT: u32 = 8;
    const K_AUDIO_UNIT_PROP_MAX_FRAMES_PER_SLICE: u32 = 14;
    const K_AUDIO_UNIT_PROP_LATENCY: u32 = 12;
    const K_AUDIO_UNIT_PROP_TAIL_TIME: u32 = 20;
    const K_AUDIO_UNIT_PROP_SET_RENDER_CALLBACK: u32 = 23;
    const K_AUDIO_FORMAT_LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
    const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
    const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;
    const K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED: u32 = 1 << 5;
    const K_PARAM_FLAG_CF_NAME_RELEASE: u32 = 1 << 4;
    const K_PARAM_FLAG_HAS_CF_NAME_STRING: u32 = 1 << 27;
    const K_PARAM_FLAG_IS_WRITABLE: u32 = 1 << 31;
    const K_PARAM_UNIT_CUSTOM: u32 = 26;
    const K_PARAM_ERR: OSStatus = -50;
    const K_CF_STRING_UTF8: u32 = 0x0800_0100;
    const K_CF_PLIST_BINARY: isize = 200;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AudioComponentDescription {
        component_type: u32,
        component_sub_type: u32,
        component_manufacturer: u32,
        component_flags: u32,
        component_flags_mask: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AudioStreamBasicDescription {
        sample_rate: f64,
        format_id: u32,
        format_flags: u32,
        bytes_per_packet: u32,
        frames_per_packet: u32,
        bytes_per_frame: u32,
        channels_per_frame: u32,
        bits_per_channel: u32,
        reserved: u32,
    }

    #[repr(C)]
    struct AudioUnitParameterInfo {
        name: [i8; 52],
        unit_name: CFStringRef,
        clump_id: u32,
        cf_name_string: CFStringRef,
        unit: u32,
        min_value: f32,
        max_value: f32,
        default_value: f32,
        flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioBuffer {
        number_channels: u32,
        data_byte_size: u32,
        data: *mut c_void,
    }

    #[repr(C)]
    struct AudioBufferList {
        number_buffers: u32,
        buffers: [AudioBuffer; 1],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AudioTimeStamp {
        sample_time: f64,
        host_time: u64,
        rate_scalar: f64,
        word_clock_time: u64,
        smpte_time: [u32; 6],
        flags: u32,
        reserved: u32,
    }

    #[repr(C)]
    struct AURenderCallbackStruct {
        input_proc: unsafe extern "C" fn(
            *mut c_void,
            *mut u32,
            *const AudioTimeStamp,
            u32,
            u32,
            *mut AudioBufferList,
        ) -> OSStatus,
        input_proc_ref_con: *mut c_void,
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn AudioComponentFindNext(
            in_component: AudioComponent,
            in_desc: *const AudioComponentDescription,
        ) -> AudioComponent;
        fn AudioComponentCopyName(
            in_component: AudioComponent,
            out_name: *mut CFStringRef,
        ) -> OSStatus;
        fn AudioComponentGetDescription(
            in_component: AudioComponent,
            out_desc: *mut AudioComponentDescription,
        ) -> OSStatus;
        fn AudioComponentInstanceNew(
            in_component: AudioComponent,
            out_instance: *mut AudioComponentInstance,
        ) -> OSStatus;
        fn AudioComponentInstanceDispose(in_instance: AudioComponentInstance) -> OSStatus;
        fn AudioUnitInitialize(in_unit: AudioComponentInstance) -> OSStatus;
        fn AudioUnitUninitialize(in_unit: AudioComponentInstance) -> OSStatus;
        fn AudioUnitReset(
            in_unit: AudioComponentInstance,
            in_scope: AudioUnitScope,
            in_element: AudioUnitElement,
        ) -> OSStatus;
        fn AudioUnitGetPropertyInfo(
            in_unit: AudioComponentInstance,
            in_id: AudioUnitPropertyID,
            in_scope: AudioUnitScope,
            in_element: AudioUnitElement,
            out_data_size: *mut u32,
            out_writable: *mut u8,
        ) -> OSStatus;
        fn AudioUnitGetProperty(
            in_unit: AudioComponentInstance,
            in_id: AudioUnitPropertyID,
            in_scope: AudioUnitScope,
            in_element: AudioUnitElement,
            out_data: *mut c_void,
            io_data_size: *mut u32,
        ) -> OSStatus;
        fn AudioUnitSetProperty(
            in_unit: AudioComponentInstance,
            in_id: AudioUnitPropertyID,
            in_scope: AudioUnitScope,
            in_element: AudioUnitElement,
            in_data: *const c_void,
            in_data_size: u32,
        ) -> OSStatus;
        fn AudioUnitGetParameter(
            in_unit: AudioComponentInstance,
            in_id: AudioUnitParameterID,
            in_scope: AudioUnitScope,
            in_element: AudioUnitElement,
            out_value: *mut f32,
        ) -> OSStatus;
        fn AudioUnitSetParameter(
            in_unit: AudioComponentInstance,
            in_id: AudioUnitParameterID,
            in_scope: AudioUnitScope,
            in_element: AudioUnitElement,
            in_value: f32,
            in_buffer_offset: u32,
        ) -> OSStatus;
        fn AudioUnitRender(
            in_unit: AudioComponentInstance,
            io_action_flags: *mut u32,
            in_time_stamp: *const AudioTimeStamp,
            in_output_bus_number: u32,
            in_number_frames: u32,
            io_data: *mut AudioBufferList,
        ) -> OSStatus;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut i8,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFDataGetLength(the_data: CFDataRef) -> isize;
        fn CFDataGetBytePtr(the_data: CFDataRef) -> *const u8;
        fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> CFDataRef;
        fn CFPropertyListCreateData(
            allocator: *const c_void,
            property_list: CFPropertyListRef,
            format: isize,
            options: usize,
            error: *mut *const c_void,
        ) -> CFDataRef;
        fn CFPropertyListCreateWithData(
            allocator: *const c_void,
            data: CFDataRef,
            options: usize,
            format: *mut isize,
            error: *mut *const c_void,
        ) -> CFPropertyListRef;
    }

    fn cf_string(cf: CFStringRef) -> String {
        if cf.is_null() {
            return String::new();
        }
        let mut buf = [0i8; 256];
        // SAFETY: `cf` is a valid CFStringRef and `buf` has capacity 256.
        let ok = unsafe {
            CFStringGetCString(cf, buf.as_mut_ptr(), buf.len() as isize, K_CF_STRING_UTF8)
        };
        if ok == 0 {
            return String::new();
        }
        let bytes: Vec<u8> = buf
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        String::from_utf8_lossy(&bytes).trim().to_string()
    }

    fn fourcc(v: u32) -> String {
        let bytes = v.to_be_bytes();
        bytes
            .iter()
            .map(|&b| {
                if (0x20..=0x7E).contains(&b) {
                    b as char
                } else {
                    '?'
                }
            })
            .collect()
    }

    fn parse_id(id: &str) -> Option<AudioComponentDescription> {
        let parts: Vec<&str> = id.split(':').collect();
        if parts.len() != 3 {
            return None;
        }
        let code = |s: &str| -> Option<u32> {
            let b = s.as_bytes();
            (b.len() == 4).then(|| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        };
        Some(AudioComponentDescription {
            component_type: code(parts[0])?,
            component_sub_type: code(parts[1])?,
            component_manufacturer: code(parts[2])?,
            component_flags: 0,
            component_flags_mask: 0,
        })
    }

    pub(super) fn list_ids() -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for kind in [K_AUDIO_UNIT_TYPE_EFFECT, K_AUDIO_UNIT_TYPE_MUSIC_EFFECT] {
            let query = AudioComponentDescription {
                component_type: kind,
                ..AudioComponentDescription::default()
            };
            let mut comp = ptr::null_mut();
            loop {
                // SAFETY: iterating installed Audio Unit components via AudioToolbox.
                comp = unsafe { AudioComponentFindNext(comp, &query) };
                if comp.is_null() {
                    break;
                }
                let mut desc = AudioComponentDescription::default();
                let mut name_cf: CFStringRef = ptr::null();
                // SAFETY: reading Audio Component description and display name.
                unsafe {
                    if AudioComponentGetDescription(comp, &mut desc) != 0 {
                        continue;
                    }
                    let _ = AudioComponentCopyName(comp, &mut name_cf);
                }
                let full = cf_string(name_cf);
                if !name_cf.is_null() {
                    // SAFETY: releasing copied CFString.
                    unsafe { CFRelease(name_cf) };
                }
                let (vendor, name) = match full.split_once(':') {
                    Some((v, n)) => (v.trim().to_string(), n.trim().to_string()),
                    None => (String::new(), full),
                };
                let id = format!(
                    "{}:{}:{}",
                    fourcc(desc.component_type),
                    fourcc(desc.component_sub_type),
                    fourcc(desc.component_manufacturer)
                );
                out.push((id, name, vendor));
            }
        }
        out
    }

    pub(super) fn scan_one(id: &str) -> Result<PluginInfo> {
        let listed = list_ids();
        let (name, vendor) = listed
            .iter()
            .find(|(i, ..)| i == id)
            .map(|(_, n, v)| (n.clone(), v.clone()))
            .unwrap_or_else(|| (id.to_string(), String::new()));
        let inst = AuInstance::open(id, 48_000.0, 2, 512)?;
        Ok(PluginInfo {
            format: PluginFormat::Au,
            id: id.to_string(),
            name,
            vendor,
            category: "Fx".into(),
            version: String::new(),
            path: PathBuf::new(),
            has_editor: false,
            parameters: inst.parameters(),
        })
    }

    struct InputState {
        channels: Vec<Vec<f32>>,
        frames: usize,
    }

    unsafe extern "C" fn render_input(
        ref_con: *mut c_void,
        _flags: *mut u32,
        _stamp: *const AudioTimeStamp,
        _bus: u32,
        num_frames: u32,
        io_data: *mut AudioBufferList,
    ) -> OSStatus {
        if ref_con.is_null() || io_data.is_null() {
            return K_PARAM_ERR;
        }
        let frames = num_frames as usize;
        let Some(need_bytes) = frames.checked_mul(size_of::<f32>()) else {
            return K_PARAM_ERR;
        };
        let Ok(need_u32) = u32::try_from(need_bytes) else {
            return K_PARAM_ERR;
        };
        // SAFETY: `ref_con` points to live `InputState` owned by the active `AuInstance`.
        let state = unsafe { &mut *(ref_con as *mut InputState) };
        // SAFETY: reading `number_buffers` from non-null `AudioBufferList`.
        let nb = unsafe { (*io_data).number_buffers as usize };
        // SAFETY: accessing contiguous `AudioBuffer` entries in `io_data`.
        let bufs = unsafe { std::slice::from_raw_parts_mut((*io_data).buffers.as_mut_ptr(), nb) };
        let take = frames.min(state.frames);
        for (c, buf) in bufs.iter_mut().enumerate() {
            if buf.data.is_null() {
                let Some(src) = state.channels.get_mut(c) else {
                    return K_PARAM_ERR;
                };
                if frames > src.len() {
                    return K_PARAM_ERR;
                }
                if take < frames {
                    src[take..frames].fill(0.0);
                }
                buf.data = src.as_mut_ptr() as *mut c_void;
                buf.data_byte_size = need_u32;
                continue;
            }
            if (buf.data_byte_size as usize) < need_bytes {
                return K_PARAM_ERR;
            }
            if need_bytes > 0 {
                // SAFETY: `buf.data` is non-null with at least `need_bytes` writable bytes.
                unsafe {
                    if let Some(src) = state.channels.get(c) {
                        if take > 0 {
                            ptr::copy_nonoverlapping(
                                src.as_ptr() as *const u8,
                                buf.data as *mut u8,
                                take * size_of::<f32>(),
                            );
                        }
                        if take < frames {
                            ptr::write_bytes(
                                (buf.data as *mut u8).add(take * size_of::<f32>()),
                                0,
                                (frames - take) * size_of::<f32>(),
                            );
                        }
                    } else {
                        ptr::write_bytes(buf.data as *mut u8, 0, need_bytes);
                    }
                }
            }
            buf.data_byte_size = need_u32;
        }
        0
    }

    pub(super) struct AuInstance {
        unit: AudioComponentInstance,
        input: Box<InputState>,
        out_bufs: Vec<Vec<f32>>,
        channels: usize,
        sample_rate: f64,
        max_block: usize,
        sample_time: f64,
    }

    impl AuInstance {
        pub(super) fn open(
            id: &str,
            sample_rate: f64,
            channels: u16,
            max_block: usize,
        ) -> Result<Self> {
            let desc = parse_id(id)
                .ok_or_else(|| Error::Invalid(format!("invalid Audio Unit id: {id}")))?;
            // SAFETY: locating the matching Audio Unit component.
            let comp = unsafe { AudioComponentFindNext(ptr::null_mut(), &desc) };
            if comp.is_null() {
                return Err(Error::Missing(format!("Audio Unit not found: {id}")));
            }
            let mut unit = ptr::null_mut();
            // SAFETY: instantiating the Audio Unit component.
            if unsafe { AudioComponentInstanceNew(comp, &mut unit) } != 0 || unit.is_null() {
                return Err(Error::Invalid(format!("failed to create Audio Unit {id}")));
            }
            let ch = usize::from(channels.max(1));
            let max_block = max_block.max(64);
            let asbd = AudioStreamBasicDescription {
                sample_rate,
                format_id: K_AUDIO_FORMAT_LINEAR_PCM,
                format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT
                    | K_AUDIO_FORMAT_FLAG_IS_PACKED
                    | K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED,
                bytes_per_packet: 4,
                frames_per_packet: 1,
                bytes_per_frame: 4,
                channels_per_frame: ch as u32,
                bits_per_channel: 32,
                reserved: 0,
            };
            let max_u32 = max_block as u32;
            let mut input = Box::new(InputState {
                channels: (0..ch).map(|_| vec![0.0f32; max_block]).collect(),
                frames: 0,
            });
            let cb = AURenderCallbackStruct {
                input_proc: render_input,
                input_proc_ref_con: input.as_mut() as *mut InputState as *mut c_void,
            };
            // SAFETY: configuring Audio Unit stream format, max frames, input callback, and initializing.
            let init_ok = unsafe {
                let s1 = AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROP_STREAM_FORMAT,
                    K_AUDIO_UNIT_SCOPE_INPUT,
                    0,
                    &raw const asbd as *const c_void,
                    size_of::<AudioStreamBasicDescription>() as u32,
                );
                let s2 = AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROP_STREAM_FORMAT,
                    K_AUDIO_UNIT_SCOPE_OUTPUT,
                    0,
                    &raw const asbd as *const c_void,
                    size_of::<AudioStreamBasicDescription>() as u32,
                );
                let s3 = AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROP_MAX_FRAMES_PER_SLICE,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &raw const max_u32 as *const c_void,
                    size_of::<u32>() as u32,
                );
                let s4 = AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROP_SET_RENDER_CALLBACK,
                    K_AUDIO_UNIT_SCOPE_INPUT,
                    0,
                    &raw const cb as *const c_void,
                    size_of::<AURenderCallbackStruct>() as u32,
                );
                s1 == 0 && s2 == 0 && s3 == 0 && s4 == 0 && AudioUnitInitialize(unit) == 0
            };
            if !init_ok {
                // SAFETY: disposing uninitialized Audio Unit on failure.
                unsafe { AudioComponentInstanceDispose(unit) };
                return Err(Error::Invalid(format!(
                    "Audio Unit initialize failed: {id}"
                )));
            }
            Ok(Self {
                unit,
                input,
                out_bufs: (0..ch).map(|_| vec![0.0f32; max_block]).collect(),
                channels: ch,
                sample_rate,
                max_block,
                sample_time: 0.0,
            })
        }

        pub(super) fn latency_samples(&self) -> u32 {
            let mut secs = 0.0f64;
            let mut size = size_of::<f64>() as u32;
            // SAFETY: querying `kAudioUnitProperty_Latency`.
            let ok = unsafe {
                AudioUnitGetProperty(
                    self.unit,
                    K_AUDIO_UNIT_PROP_LATENCY,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &raw mut secs as *mut c_void,
                    &mut size,
                )
            };
            if ok == 0 && secs.is_finite() && secs > 0.0 {
                (secs * self.sample_rate).round() as u32
            } else {
                0
            }
        }

        pub(super) fn tail_samples(&self) -> u32 {
            let mut secs = 0.0f64;
            let mut size = size_of::<f64>() as u32;
            // SAFETY: querying `kAudioUnitProperty_TailTime`.
            let ok = unsafe {
                AudioUnitGetProperty(
                    self.unit,
                    K_AUDIO_UNIT_PROP_TAIL_TIME,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &raw mut secs as *mut c_void,
                    &mut size,
                )
            };
            if ok == 0 && secs.is_finite() && secs > 0.0 {
                (secs * self.sample_rate).round() as u32
            } else {
                0
            }
        }

        pub(super) fn parameters(&self) -> Vec<PluginParamInfo> {
            let mut size = 0u32;
            // SAFETY: querying parameter list byte size.
            if unsafe {
                AudioUnitGetPropertyInfo(
                    self.unit,
                    K_AUDIO_UNIT_PROP_PARAMETER_LIST,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &mut size,
                    ptr::null_mut(),
                )
            } != 0
                || size == 0
            {
                return Vec::new();
            }
            let count = size as usize / size_of::<AudioUnitParameterID>();
            let mut ids = vec![0u32; count];
            // SAFETY: reading parameter IDs into `ids`.
            if unsafe {
                AudioUnitGetProperty(
                    self.unit,
                    K_AUDIO_UNIT_PROP_PARAMETER_LIST,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    ids.as_mut_ptr() as *mut c_void,
                    &mut size,
                )
            } != 0
            {
                return Vec::new();
            }
            let mut out = Vec::new();
            for id in ids {
                // SAFETY: zero-initialized `AudioUnitParameterInfo` filled by AudioUnitGetProperty.
                let mut info: AudioUnitParameterInfo = unsafe { std::mem::zeroed() };
                let mut isize_b = size_of::<AudioUnitParameterInfo>() as u32;
                // SAFETY: querying metadata for parameter `id`.
                if unsafe {
                    AudioUnitGetProperty(
                        self.unit,
                        K_AUDIO_UNIT_PROP_PARAMETER_INFO,
                        K_AUDIO_UNIT_SCOPE_GLOBAL,
                        id,
                        &raw mut info as *mut c_void,
                        &mut isize_b,
                    )
                } != 0
                {
                    continue;
                }
                let has_cf = info.flags & K_PARAM_FLAG_HAS_CF_NAME_STRING != 0
                    && !info.cf_name_string.is_null();
                let release_cf = info.flags & K_PARAM_FLAG_CF_NAME_RELEASE != 0;
                let name = if has_cf {
                    let s = cf_string(info.cf_name_string);
                    if release_cf {
                        // SAFETY: `CFNameRelease` flag grants ownership of `cf_name_string`.
                        unsafe { CFRelease(info.cf_name_string) };
                    }
                    s
                } else {
                    let bytes: Vec<u8> = info
                        .name
                        .iter()
                        .take_while(|&&c| c != 0)
                        .map(|&c| c as u8)
                        .collect();
                    String::from_utf8_lossy(&bytes).trim().to_string()
                };
                let units = if info.unit == K_PARAM_UNIT_CUSTOM && !info.unit_name.is_null() {
                    let s = cf_string(info.unit_name);
                    if release_cf {
                        // SAFETY: `CFNameRelease` flag grants ownership of `unit_name`.
                        unsafe { CFRelease(info.unit_name) };
                    }
                    s
                } else {
                    String::new()
                };
                let default = f64::from(info.default_value);
                let display = if units.is_empty() {
                    format!("{default:.2}")
                } else {
                    format!("{default:.2} {units}")
                };
                out.push(PluginParamInfo {
                    id,
                    name,
                    units,
                    min: f64::from(info.min_value),
                    max: f64::from(info.max_value),
                    default,
                    step_count: if info.unit == 1 { 1 } else { 0 },
                    read_only: info.flags & K_PARAM_FLAG_IS_WRITABLE == 0,
                    bypass: false,
                    display,
                });
            }
            out
        }

        pub(super) fn param_values(&self) -> Vec<(u32, f64, String)> {
            self.parameters()
                .into_iter()
                .map(|p| {
                    let mut v = p.default as f32;
                    // SAFETY: reading Audio Unit parameter value.
                    let _ = unsafe {
                        AudioUnitGetParameter(self.unit, p.id, K_AUDIO_UNIT_SCOPE_GLOBAL, 0, &mut v)
                    };
                    let val = f64::from(v);
                    let disp = if p.units.is_empty() {
                        format!("{val:.2}")
                    } else {
                        format!("{val:.2} {}", p.units)
                    };
                    (p.id, val, disp)
                })
                .collect()
        }

        pub(super) fn set_param(&mut self, id: u32, value: f64) -> String {
            // SAFETY: setting Audio Unit parameter value on global scope.
            let _ = unsafe {
                AudioUnitSetParameter(self.unit, id, K_AUDIO_UNIT_SCOPE_GLOBAL, 0, value as f32, 0)
            };
            format!("{value:.2}")
        }

        pub(super) fn get_state(&self) -> Vec<u8> {
            let mut plist: CFPropertyListRef = ptr::null();
            let mut size = size_of::<CFPropertyListRef>() as u32;
            // SAFETY: reading `kAudioUnitProperty_ClassInfo` plist and serializing to binary data.
            unsafe {
                if AudioUnitGetProperty(
                    self.unit,
                    K_AUDIO_UNIT_PROP_CLASS_INFO,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &raw mut plist as *mut c_void,
                    &mut size,
                ) != 0
                    || plist.is_null()
                {
                    return Vec::new();
                }
                let data = CFPropertyListCreateData(
                    ptr::null(),
                    plist,
                    K_CF_PLIST_BINARY,
                    0,
                    ptr::null_mut(),
                );
                CFRelease(plist);
                if data.is_null() {
                    return Vec::new();
                }
                let len = CFDataGetLength(data).max(0) as usize;
                let ptr = CFDataGetBytePtr(data);
                let bytes = if len > 0 && !ptr.is_null() {
                    std::slice::from_raw_parts(ptr, len).to_vec()
                } else {
                    Vec::new()
                };
                CFRelease(data);
                bytes
            }
        }

        pub(super) fn set_state(&mut self, bytes: &[u8]) {
            if bytes.is_empty() {
                return;
            }
            // SAFETY: deserializing binary plist and applying via `kAudioUnitProperty_ClassInfo`.
            unsafe {
                let data = CFDataCreate(ptr::null(), bytes.as_ptr(), bytes.len() as isize);
                if data.is_null() {
                    return;
                }
                let plist = CFPropertyListCreateWithData(
                    ptr::null(),
                    data,
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                );
                CFRelease(data);
                if plist.is_null() {
                    return;
                }
                let _ = AudioUnitSetProperty(
                    self.unit,
                    K_AUDIO_UNIT_PROP_CLASS_INFO,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &raw const plist as *const c_void,
                    size_of::<CFPropertyListRef>() as u32,
                );
                CFRelease(plist);
            }
        }

        pub(super) fn reset(&mut self) {
            // SAFETY: resetting Audio Unit internal buffers.
            unsafe {
                let _ = AudioUnitReset(self.unit, K_AUDIO_UNIT_SCOPE_GLOBAL, 0);
            }
            self.sample_time = 0.0;
        }

        pub(super) fn process(&mut self, interleaved: &mut [f32]) {
            let ch = self.channels;
            if ch == 0 || interleaved.is_empty() {
                return;
            }
            let total = interleaved.len() / ch;
            let mut offset = 0;
            while offset < total {
                let frames = (total - offset).min(self.max_block);
                self.input.frames = frames;
                for c in 0..ch {
                    for f in 0..frames {
                        self.input.channels[c][f] = interleaved[(offset + f) * ch + c];
                    }
                    self.out_bufs[c][..frames].fill(0.0);
                }
                let list_bytes =
                    size_of::<u32>() + size_of::<u32>() + ch * size_of::<AudioBuffer>();
                let mut raw = vec![0u64; list_bytes.div_ceil(size_of::<u64>())];
                let list_ptr = raw.as_mut_ptr() as *mut AudioBufferList;
                // SAFETY: `raw` is 8-byte aligned and sized for `ch` `AudioBuffer` entries.
                unsafe {
                    (*list_ptr).number_buffers = ch as u32;
                    let bufs = std::slice::from_raw_parts_mut((*list_ptr).buffers.as_mut_ptr(), ch);
                    for (c, b) in bufs.iter_mut().enumerate() {
                        b.number_channels = 1;
                        b.data_byte_size = (frames * size_of::<f32>()) as u32;
                        b.data = self.out_bufs[c].as_mut_ptr() as *mut c_void;
                    }
                    let mut flags = 0u32;
                    let stamp = AudioTimeStamp {
                        sample_time: self.sample_time,
                        flags: 1,
                        ..AudioTimeStamp::default()
                    };
                    let ok =
                        AudioUnitRender(self.unit, &mut flags, &stamp, 0, frames as u32, list_ptr);
                    if ok == 0 {
                        for f in 0..frames {
                            for c in 0..ch {
                                let s = self.out_bufs[c][f];
                                interleaved[(offset + f) * ch + c] =
                                    if s.is_finite() { s } else { 0.0 };
                            }
                        }
                    }
                }
                self.sample_time += frames as f64;
                offset += frames;
            }
        }
    }

    impl Drop for AuInstance {
        fn drop(&mut self) {
            // SAFETY: uninitializing and disposing Audio Unit instance.
            unsafe {
                let _ = AudioUnitUninitialize(self.unit);
                let _ = AudioComponentInstanceDispose(self.unit);
            }
        }
    }
}

pub(crate) fn list_ids() -> Vec<(String, String, String)> {
    #[cfg(target_os = "macos")]
    {
        mac::list_ids()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

pub(crate) fn scan_one(id: &str) -> Result<PluginInfo> {
    #[cfg(target_os = "macos")]
    {
        mac::scan_one(id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = id;
        Err(Error::Invalid(
            "Audio Units are available on macOS only".into(),
        ))
    }
}

pub(crate) struct AuInstance {
    #[cfg(target_os = "macos")]
    inner: mac::AuInstance,
}

impl AuInstance {
    pub(crate) fn open(
        id: &str,
        sample_rate: f64,
        channels: u16,
        max_block: usize,
    ) -> Result<Self> {
        #[cfg(target_os = "macos")]
        {
            Ok(Self {
                inner: mac::AuInstance::open(id, sample_rate, channels, max_block)?,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (id, sample_rate, channels, max_block);
            Err(Error::Invalid(
                "Audio Units are available on macOS only".into(),
            ))
        }
    }

    pub(crate) fn latency_samples(&self) -> u32 {
        #[cfg(target_os = "macos")]
        {
            self.inner.latency_samples()
        }
        #[cfg(not(target_os = "macos"))]
        {
            0
        }
    }

    pub(crate) fn tail_samples(&self) -> u32 {
        #[cfg(target_os = "macos")]
        {
            self.inner.tail_samples()
        }
        #[cfg(not(target_os = "macos"))]
        {
            0
        }
    }

    pub(crate) fn parameters(&self) -> Vec<PluginParamInfo> {
        #[cfg(target_os = "macos")]
        {
            self.inner.parameters()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Vec::new()
        }
    }

    pub(crate) fn param_values(&self) -> Vec<(u32, f64, String)> {
        #[cfg(target_os = "macos")]
        {
            self.inner.param_values()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Vec::new()
        }
    }

    pub(crate) fn set_param(&mut self, id: u32, value: f64) -> String {
        #[cfg(target_os = "macos")]
        {
            self.inner.set_param(id, value)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (id, value);
            String::new()
        }
    }

    pub(crate) fn get_state(&self) -> Vec<u8> {
        #[cfg(target_os = "macos")]
        {
            self.inner.get_state()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Vec::new()
        }
    }

    pub(crate) fn set_state(&mut self, bytes: &[u8]) {
        #[cfg(target_os = "macos")]
        {
            self.inner.set_state(bytes);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = bytes;
        }
    }

    pub(crate) fn reset(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.inner.reset();
        }
    }

    pub(crate) fn process(&mut self, interleaved: &mut [f32]) {
        #[cfg(target_os = "macos")]
        {
            self.inner.process(interleaved);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = interleaved;
        }
    }
}
