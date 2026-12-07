use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr;

use vidcut_core::model::PluginFormat;
use vidcut_core::plugins::{PluginInfo, PluginParamInfo};

use crate::error::{Error, Result};

const CLAP_EVENT_PARAM_VALUE: u16 = 5;
const CLAP_PARAM_IS_STEPPED: u32 = 1 << 0;
const CLAP_PARAM_IS_READONLY: u32 = 1 << 6;
const CLAP_PARAM_IS_BYPASS: u32 = 1 << 7;
const CLAP_PARAM_IS_HIDDEN: u32 = 1 << 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct ClapVersion {
    major: u32,
    minor: u32,
    revision: u32,
}

const CLAP_VERSION: ClapVersion = ClapVersion {
    major: 1,
    minor: 2,
    revision: 0,
};

#[repr(C)]
struct ClapPluginEntry {
    clap_version: ClapVersion,
    init: unsafe extern "C" fn(*const c_char) -> bool,
    deinit: unsafe extern "C" fn(),
    get_factory: unsafe extern "C" fn(*const c_char) -> *const c_void,
}

#[repr(C)]
struct ClapPluginDescriptor {
    clap_version: ClapVersion,
    id: *const c_char,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    manual_url: *const c_char,
    support_url: *const c_char,
    version: *const c_char,
    description: *const c_char,
    features: *const *const c_char,
}

#[repr(C)]
struct ClapHost {
    clap_version: ClapVersion,
    host_data: *mut c_void,
    name: *const c_char,
    vendor: *const c_char,
    url: *const c_char,
    version: *const c_char,
    get_extension: unsafe extern "C" fn(*const ClapHost, *const c_char) -> *const c_void,
    request_restart: unsafe extern "C" fn(*const ClapHost),
    request_process: unsafe extern "C" fn(*const ClapHost),
    request_callback: unsafe extern "C" fn(*const ClapHost),
}

#[repr(C)]
struct ClapPluginFactory {
    get_plugin_count: unsafe extern "C" fn(*const ClapPluginFactory) -> u32,
    get_plugin_descriptor:
        unsafe extern "C" fn(*const ClapPluginFactory, u32) -> *const ClapPluginDescriptor,
    create_plugin: unsafe extern "C" fn(
        *const ClapPluginFactory,
        *const ClapHost,
        *const c_char,
    ) -> *const ClapPlugin,
}

#[repr(C)]
struct ClapAudioBuffer {
    data32: *mut *mut f32,
    data64: *mut *mut f64,
    channel_count: u32,
    latency: u32,
    constant_mask: u64,
}

#[repr(C)]
struct ClapEventHeader {
    size: u32,
    time: u32,
    space_id: u16,
    event_type: u16,
    flags: u32,
}

#[repr(C)]
struct ClapEventParamValue {
    header: ClapEventHeader,
    param_id: u32,
    cookie: *mut c_void,
    note_id: i32,
    port_index: i16,
    channel: i16,
    key: i16,
    value: f64,
}

#[repr(C)]
struct ClapInputEvents {
    ctx: *mut c_void,
    size: unsafe extern "C" fn(*const ClapInputEvents) -> u32,
    get: unsafe extern "C" fn(*const ClapInputEvents, u32) -> *const ClapEventHeader,
}

#[repr(C)]
struct ClapOutputEvents {
    ctx: *mut c_void,
    try_push: unsafe extern "C" fn(*const ClapOutputEvents, *const ClapEventHeader) -> bool,
}

#[repr(C)]
struct ClapProcess {
    steady_time: i64,
    frames_count: u32,
    transport: *const c_void,
    audio_inputs: *const ClapAudioBuffer,
    audio_outputs: *mut ClapAudioBuffer,
    audio_inputs_count: u32,
    audio_outputs_count: u32,
    in_events: *const ClapInputEvents,
    out_events: *const ClapOutputEvents,
}

#[repr(C)]
struct ClapPlugin {
    desc: *const ClapPluginDescriptor,
    plugin_data: *mut c_void,
    init: unsafe extern "C" fn(*const ClapPlugin) -> bool,
    destroy: unsafe extern "C" fn(*const ClapPlugin),
    activate: unsafe extern "C" fn(*const ClapPlugin, f64, u32, u32) -> bool,
    deactivate: unsafe extern "C" fn(*const ClapPlugin),
    start_processing: unsafe extern "C" fn(*const ClapPlugin) -> bool,
    stop_processing: unsafe extern "C" fn(*const ClapPlugin),
    reset: unsafe extern "C" fn(*const ClapPlugin),
    process: unsafe extern "C" fn(*const ClapPlugin, *const ClapProcess) -> i32,
    get_extension: unsafe extern "C" fn(*const ClapPlugin, *const c_char) -> *const c_void,
    on_main_thread: unsafe extern "C" fn(*const ClapPlugin),
}

#[repr(C)]
struct ClapParamInfo {
    id: u32,
    flags: u32,
    cookie: *mut c_void,
    name: [c_char; 256],
    module: [c_char; 1024],
    min_value: f64,
    max_value: f64,
    default_value: f64,
}

#[repr(C)]
struct ClapPluginParams {
    count: unsafe extern "C" fn(*const ClapPlugin) -> u32,
    get_info: unsafe extern "C" fn(*const ClapPlugin, u32, *mut ClapParamInfo) -> bool,
    get_value: unsafe extern "C" fn(*const ClapPlugin, u32, *mut f64) -> bool,
    value_to_text: unsafe extern "C" fn(*const ClapPlugin, u32, f64, *mut c_char, u32) -> bool,
    text_to_value: unsafe extern "C" fn(*const ClapPlugin, u32, *const c_char, *mut f64) -> bool,
    flush: unsafe extern "C" fn(*const ClapPlugin, *const ClapInputEvents, *const ClapOutputEvents),
}

#[repr(C)]
struct ClapOStream {
    ctx: *mut c_void,
    write: unsafe extern "C" fn(*const ClapOStream, *const c_void, u64) -> i64,
}

#[repr(C)]
struct ClapIStream {
    ctx: *mut c_void,
    read: unsafe extern "C" fn(*const ClapIStream, *mut c_void, u64) -> i64,
}

#[repr(C)]
struct ClapPluginState {
    save: unsafe extern "C" fn(*const ClapPlugin, *const ClapOStream) -> bool,
    load: unsafe extern "C" fn(*const ClapPlugin, *const ClapIStream) -> bool,
}

#[repr(C)]
struct ClapPluginLatency {
    get: unsafe extern "C" fn(*const ClapPlugin) -> u32,
}

#[repr(C)]
struct ClapPluginTail {
    get: unsafe extern "C" fn(*const ClapPlugin) -> u32,
}

unsafe extern "C" fn host_get_extension(
    _host: *const ClapHost,
    _id: *const c_char,
) -> *const c_void {
    ptr::null()
}

unsafe extern "C" fn host_noop(_host: *const ClapHost) {}

fn make_host() -> Box<ClapHost> {
    Box::new(ClapHost {
        clap_version: CLAP_VERSION,
        host_data: ptr::null_mut(),
        name: c"vidcut".as_ptr(),
        vendor: c"vidcut".as_ptr(),
        url: c"".as_ptr(),
        version: c"0.1.0".as_ptr(),
        get_extension: host_get_extension,
        request_restart: host_noop,
        request_process: host_noop,
        request_callback: host_noop,
    })
}

unsafe extern "C" fn in_events_size(list: *const ClapInputEvents) -> u32 {
    // SAFETY: `ctx` points to a live `Vec<ClapEventParamValue>` for the duration of the call.
    unsafe { (*((*list).ctx as *const Vec<ClapEventParamValue>)).len() as u32 }
}

unsafe extern "C" fn in_events_get(
    list: *const ClapInputEvents,
    index: u32,
) -> *const ClapEventHeader {
    // SAFETY: `ctx` points to a live `Vec<ClapEventParamValue>`.
    let events = unsafe { &*((*list).ctx as *const Vec<ClapEventParamValue>) };
    events
        .get(index as usize)
        .map_or(ptr::null(), |e| &raw const e.header)
}

unsafe extern "C" fn out_events_push(
    _list: *const ClapOutputEvents,
    _event: *const ClapEventHeader,
) -> bool {
    true
}

unsafe extern "C" fn ostream_write(
    stream: *const ClapOStream,
    buffer: *const c_void,
    size: u64,
) -> i64 {
    if buffer.is_null() {
        return -1;
    }
    // SAFETY: `ctx` points to a live `Vec<u8>` and `buffer` has `size` readable bytes.
    let dst = unsafe { &mut *((*stream).ctx as *mut Vec<u8>) };
    // SAFETY: `buffer` is non-null with `size` bytes.
    let src = unsafe { std::slice::from_raw_parts(buffer as *const u8, size as usize) };
    dst.extend_from_slice(src);
    size as i64
}

struct ReadCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

unsafe extern "C" fn istream_read(
    stream: *const ClapIStream,
    buffer: *mut c_void,
    size: u64,
) -> i64 {
    if buffer.is_null() {
        return -1;
    }
    // SAFETY: `ctx` points to a live `ReadCursor` and `buffer` has room for `size` bytes.
    let cur = unsafe { &mut *((*stream).ctx as *mut ReadCursor<'_>) };
    let avail = cur.data.len().saturating_sub(cur.pos);
    let take = (size as usize).min(avail);
    if take > 0 {
        // SAFETY: `buffer` holds at least `take` writable bytes.
        unsafe {
            ptr::copy_nonoverlapping(cur.data.as_ptr().add(cur.pos), buffer as *mut u8, take);
        }
        cur.pos += take;
    }
    take as i64
}

fn c_ptr_str(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: plugin descriptor pointers are NUL-terminated C strings.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .trim()
        .to_string()
}

fn c_buf_str(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

fn features_of(mut list: *const *const c_char) -> Vec<String> {
    let mut out = Vec::new();
    if list.is_null() {
        return out;
    }
    for _ in 0..64 {
        // SAFETY: `features` is a NULL-terminated array of C strings per the CLAP ABI.
        let item = unsafe { *list };
        if item.is_null() {
            break;
        }
        out.push(c_ptr_str(item));
        // SAFETY: advancing to the next element before the NULL sentinel.
        list = unsafe { list.add(1) };
    }
    out
}

pub(crate) fn resolve_binary(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    #[cfg(target_os = "macos")]
    if path.is_dir() {
        let dir = path.join("Contents").join("MacOS");
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

struct ClapModule {
    _lib: libloading::Library,
    entry: *const ClapPluginEntry,
    factory: *const ClapPluginFactory,
}

impl ClapModule {
    fn open(path: &Path) -> Result<Self> {
        let bin = resolve_binary(path)
            .ok_or_else(|| Error::Missing(format!("no CLAP binary in {}", path.display())))?;
        let cpath = CString::new(bin.to_string_lossy().as_bytes())
            .map_err(|_| Error::Invalid("plugin path contains NUL".into()))?;
        // SAFETY: loading a third-party CLAP binary inside the isolated worker process.
        let lib = unsafe { libloading::Library::new(&bin) }
            .map_err(|e| Error::Invalid(format!("loading {}: {e}", bin.display())))?;
        // SAFETY: reading exported `clap_entry` symbol.
        let entry: *const ClapPluginEntry = unsafe {
            let sym: libloading::Symbol<'_, *const ClapPluginEntry> = lib
                .get(b"clap_entry\0")
                .map_err(|e| Error::Invalid(format!("missing clap_entry: {e}")))?;
            *sym
        };
        if entry.is_null() {
            return Err(Error::Invalid("clap_entry is null".into()));
        }
        // SAFETY: initializing CLAP entry with module path.
        if !unsafe { ((*entry).init)(cpath.as_ptr()) } {
            return Err(Error::Invalid("clap_entry.init returned false".into()));
        }
        // SAFETY: requesting CLAP plugin factory.
        let factory = unsafe {
            ((*entry).get_factory)(c"clap.plugin-factory".as_ptr()) as *const ClapPluginFactory
        };
        if factory.is_null() {
            // SAFETY: deinitializing CLAP entry on missing factory.
            unsafe { ((*entry).deinit)() };
            return Err(Error::Invalid("CLAP module has no plugin factory".into()));
        }
        Ok(Self {
            _lib: lib,
            entry,
            factory,
        })
    }
}

impl Drop for ClapModule {
    fn drop(&mut self) {
        // SAFETY: calling CLAP `deinit` before library unload.
        unsafe { ((*self.entry).deinit)() };
    }
}

pub(crate) fn scan_module(path: &Path) -> Result<Vec<PluginInfo>> {
    let module = ClapModule::open(path)?;
    // SAFETY: `module.factory` is a live `ClapPluginFactory`.
    let count = unsafe { ((*module.factory).get_plugin_count)(module.factory) };
    let mut found = Vec::new();
    for i in 0..count {
        // SAFETY: reading plugin descriptor at index `i`.
        let desc = unsafe { ((*module.factory).get_plugin_descriptor)(module.factory, i) };
        if desc.is_null() {
            continue;
        }
        // SAFETY: `desc` is non-null and valid for the lifetime of the factory.
        let (id, name, vendor, version, features) = unsafe {
            (
                c_ptr_str((*desc).id),
                c_ptr_str((*desc).name),
                c_ptr_str((*desc).vendor),
                c_ptr_str((*desc).version),
                features_of((*desc).features),
            )
        };
        let is_instrument = features.iter().any(|f| f == "instrument")
            && !features.iter().any(|f| f == "audio-effect");
        if id.is_empty() || is_instrument {
            continue;
        }
        let category = features.join("|");
        let (parameters, has_editor) =
            match ClapInstance::open_from_module(&module, &id, 48_000.0, 2, 512) {
                Ok(inst) => (inst.parameters(), inst.has_editor()),
                Err(_) => (Vec::new(), false),
            };
        found.push(PluginInfo {
            format: PluginFormat::Clap,
            id,
            name,
            vendor,
            category,
            version,
            path: path.to_path_buf(),
            has_editor,
            parameters,
        });
    }
    Ok(found)
}

pub(crate) struct ClapInstance {
    _module: Option<ClapModule>,
    _host: Box<ClapHost>,
    plugin: *const ClapPlugin,
    params_ext: *const ClapPluginParams,
    state_ext: *const ClapPluginState,
    latency_ext: *const ClapPluginLatency,
    tail_ext: *const ClapPluginTail,
    channels: usize,
    max_block: usize,
    in_bufs: Vec<Vec<f32>>,
    out_bufs: Vec<Vec<f32>>,
    in_ptrs: Vec<*mut f32>,
    out_ptrs: Vec<*mut f32>,
    pending: Vec<ClapEventParamValue>,
    steady_time: i64,
    activated: bool,
    processing: bool,
}

impl ClapInstance {
    pub(crate) fn open(
        path: &Path,
        id: &str,
        sample_rate: f64,
        channels: u16,
        max_block: usize,
    ) -> Result<Self> {
        let module = ClapModule::open(path)?;
        let mut inst = Self::open_from_module(&module, id, sample_rate, channels, max_block)?;
        inst._module = Some(module);
        Ok(inst)
    }

    fn open_from_module(
        module: &ClapModule,
        id: &str,
        sample_rate: f64,
        channels: u16,
        max_block: usize,
    ) -> Result<Self> {
        let channels = usize::from(channels.max(1));
        let max_block = max_block.max(64);
        let cid = CString::new(id).map_err(|_| Error::Invalid("CLAP id contains NUL".into()))?;
        let host = make_host();
        // SAFETY: creating CLAP plugin instance with a boxed host that outlives it.
        let plugin = unsafe {
            ((*module.factory).create_plugin)(module.factory, host.as_ref(), cid.as_ptr())
        };
        if plugin.is_null() {
            return Err(Error::Invalid(format!("CLAP plugin not found: {id}")));
        }
        // SAFETY: initializing CLAP plugin instance.
        if !unsafe { ((*plugin).init)(plugin) } {
            // SAFETY: destroying plugin whose init returned false.
            unsafe { ((*plugin).destroy)(plugin) };
            return Err(Error::Invalid("CLAP plugin init failed".into()));
        }
        // SAFETY: querying standard CLAP extensions.
        let (params_ext, state_ext, latency_ext, tail_ext) = unsafe {
            let ext = (*plugin).get_extension;
            (
                ext(plugin, c"clap.params".as_ptr()) as *const ClapPluginParams,
                ext(plugin, c"clap.state".as_ptr()) as *const ClapPluginState,
                ext(plugin, c"clap.latency".as_ptr()) as *const ClapPluginLatency,
                ext(plugin, c"clap.tail".as_ptr()) as *const ClapPluginTail,
            )
        };
        // SAFETY: activating CLAP plugin for audio processing.
        if !unsafe { ((*plugin).activate)(plugin, sample_rate, 1, max_block as u32) } {
            // SAFETY: destroying plugin that failed to activate.
            unsafe { ((*plugin).destroy)(plugin) };
            return Err(Error::Invalid("CLAP activate failed".into()));
        }
        // SAFETY: starting audio processing.
        let processing = unsafe { ((*plugin).start_processing)(plugin) };
        Ok(Self {
            _module: None,
            _host: host,
            plugin,
            params_ext,
            state_ext,
            latency_ext,
            tail_ext,
            channels,
            max_block,
            in_bufs: (0..channels).map(|_| vec![0.0f32; max_block]).collect(),
            out_bufs: (0..channels).map(|_| vec![0.0f32; max_block]).collect(),
            in_ptrs: vec![ptr::null_mut(); channels],
            out_ptrs: vec![ptr::null_mut(); channels],
            pending: Vec::new(),
            steady_time: 0,
            activated: true,
            processing,
        })
    }

    pub(crate) fn has_editor(&self) -> bool {
        // SAFETY: querying optional `clap.gui` extension.
        unsafe { !(((*self.plugin).get_extension)(self.plugin, c"clap.gui".as_ptr())).is_null() }
    }

    pub(crate) fn latency_samples(&self) -> u32 {
        if self.latency_ext.is_null() {
            return 0;
        }
        // SAFETY: calling `clap.latency.get`.
        unsafe { ((*self.latency_ext).get)(self.plugin) }
    }

    pub(crate) fn tail_samples(&self) -> u32 {
        if self.tail_ext.is_null() {
            return 0;
        }
        // SAFETY: calling `clap.tail.get`.
        let raw = unsafe { ((*self.tail_ext).get)(self.plugin) };
        if raw == u32::MAX { 0 } else { raw }
    }

    pub(crate) fn parameters(&self) -> Vec<PluginParamInfo> {
        if self.params_ext.is_null() {
            return Vec::new();
        }
        // SAFETY: querying CLAP parameter count.
        let count = unsafe { ((*self.params_ext).count)(self.plugin) };
        let mut out = Vec::new();
        for i in 0..count {
            // SAFETY: zero-initialized `ClapParamInfo` filled by `get_info`.
            let mut info: ClapParamInfo = unsafe { std::mem::zeroed() };
            // SAFETY: querying parameter metadata at index `i`.
            if !unsafe { ((*self.params_ext).get_info)(self.plugin, i, &mut info) } {
                continue;
            }
            if info.flags & CLAP_PARAM_IS_HIDDEN != 0 {
                continue;
            }
            let step_count = if info.flags & CLAP_PARAM_IS_STEPPED != 0 {
                (info.max_value - info.min_value).round().max(1.0) as u32
            } else {
                0
            };
            let display = self.format_param(info.id, info.default_value);
            out.push(PluginParamInfo {
                id: info.id,
                name: c_buf_str(&info.name),
                units: String::new(),
                min: info.min_value,
                max: info.max_value,
                default: info.default_value,
                step_count,
                read_only: info.flags & CLAP_PARAM_IS_READONLY != 0,
                bypass: info.flags & CLAP_PARAM_IS_BYPASS != 0,
                display,
            });
        }
        out
    }

    pub(crate) fn format_param(&self, id: u32, value: f64) -> String {
        if !self.params_ext.is_null() {
            let mut buf = [0 as c_char; 128];
            // SAFETY: formatting parameter value via `clap.params.value_to_text`.
            if unsafe {
                ((*self.params_ext).value_to_text)(
                    self.plugin,
                    id,
                    value,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                )
            } {
                let s = c_buf_str(&buf);
                if !s.is_empty() {
                    return s;
                }
            }
        }
        format!("{value:.3}")
    }

    pub(crate) fn param_values(&self) -> Vec<(u32, f64, String)> {
        if self.params_ext.is_null() {
            return Vec::new();
        }
        self.parameters()
            .into_iter()
            .map(|p| {
                let mut v = p.default;
                // SAFETY: querying current parameter value.
                let _ = unsafe { ((*self.params_ext).get_value)(self.plugin, p.id, &mut v) };
                let v = if v.is_finite() { v } else { p.default };
                let text = self.format_param(p.id, v);
                (p.id, v, text)
            })
            .collect()
    }

    pub(crate) fn set_param(&mut self, id: u32, value: f64) -> String {
        let ev = ClapEventParamValue {
            header: ClapEventHeader {
                size: size_of::<ClapEventParamValue>() as u32,
                time: 0,
                space_id: 0,
                event_type: CLAP_EVENT_PARAM_VALUE,
                flags: 0,
            },
            param_id: id,
            cookie: ptr::null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value,
        };
        self.pending.push(ev);
        if !self.params_ext.is_null() {
            let in_ev = ClapInputEvents {
                ctx: &raw mut self.pending as *mut c_void,
                size: in_events_size,
                get: in_events_get,
            };
            let out_ev = ClapOutputEvents {
                ctx: ptr::null_mut(),
                try_push: out_events_push,
            };
            // SAFETY: flushing parameter change to plugin.
            unsafe { ((*self.params_ext).flush)(self.plugin, &in_ev, &out_ev) };
            self.pending.clear();
        }
        self.format_param(id, value)
    }

    pub(crate) fn get_state(&self) -> Vec<u8> {
        if self.state_ext.is_null() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let stream = ClapOStream {
            ctx: &raw mut out as *mut c_void,
            write: ostream_write,
        };
        // SAFETY: saving plugin state into `out`.
        let ok = unsafe { ((*self.state_ext).save)(self.plugin, &stream) };
        if ok { out } else { Vec::new() }
    }

    pub(crate) fn set_state(&mut self, bytes: &[u8]) {
        if self.state_ext.is_null() || bytes.is_empty() {
            return;
        }
        let mut cur = ReadCursor {
            data: bytes,
            pos: 0,
        };
        let stream = ClapIStream {
            ctx: &raw mut cur as *mut c_void,
            read: istream_read,
        };
        // SAFETY: loading plugin state from `cur`.
        let _ = unsafe { ((*self.state_ext).load)(self.plugin, &stream) };
    }

    pub(crate) fn reset(&mut self) {
        // SAFETY: calling CLAP `reset`.
        unsafe { ((*self.plugin).reset)(self.plugin) };
        self.steady_time = 0;
    }

    pub(crate) fn process(&mut self, interleaved: &mut [f32]) {
        let ch = self.channels;
        if ch == 0 || interleaved.is_empty() {
            return;
        }
        let total = interleaved.len() / ch;
        let mut offset = 0;
        while offset < total {
            let frames = (total - offset).min(self.max_block);
            for c in 0..ch {
                let dst = &mut self.in_bufs[c][..frames];
                for f in 0..frames {
                    dst[f] = interleaved[(offset + f) * ch + c];
                }
                self.out_bufs[c][..frames].fill(0.0);
                self.in_ptrs[c] = self.in_bufs[c].as_mut_ptr();
                self.out_ptrs[c] = self.out_bufs[c].as_mut_ptr();
            }
            let in_bus = ClapAudioBuffer {
                data32: self.in_ptrs.as_mut_ptr(),
                data64: ptr::null_mut(),
                channel_count: ch as u32,
                latency: 0,
                constant_mask: 0,
            };
            let mut out_bus = ClapAudioBuffer {
                data32: self.out_ptrs.as_mut_ptr(),
                data64: ptr::null_mut(),
                channel_count: ch as u32,
                latency: 0,
                constant_mask: 0,
            };
            let in_ev = ClapInputEvents {
                ctx: &raw mut self.pending as *mut c_void,
                size: in_events_size,
                get: in_events_get,
            };
            let out_ev = ClapOutputEvents {
                ctx: ptr::null_mut(),
                try_push: out_events_push,
            };
            let proc = ClapProcess {
                steady_time: self.steady_time,
                frames_count: frames as u32,
                transport: ptr::null(),
                audio_inputs: &in_bus,
                audio_outputs: &mut out_bus,
                audio_inputs_count: 1,
                audio_outputs_count: 1,
                in_events: &in_ev,
                out_events: &out_ev,
            };
            // SAFETY: all buffers and event lists live for the `process` call.
            let _ = unsafe { ((*self.plugin).process)(self.plugin, &proc) };
            self.pending.clear();
            for f in 0..frames {
                for c in 0..ch {
                    let s = self.out_bufs[c][f];
                    interleaved[(offset + f) * ch + c] = if s.is_finite() { s } else { 0.0 };
                }
            }
            self.steady_time += frames as i64;
            offset += frames;
        }
    }
}

impl Drop for ClapInstance {
    fn drop(&mut self) {
        // SAFETY: cleanly stopping, deactivating, and destroying the CLAP plugin instance.
        unsafe {
            if self.processing {
                ((*self.plugin).stop_processing)(self.plugin);
            }
            if self.activated {
                ((*self.plugin).deactivate)(self.plugin);
            }
            ((*self.plugin).destroy)(self.plugin);
        }
    }
}
