use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Mutex;

use vidcut_project::model::PluginFormat;
use vidcut_project::plugins::{PluginInfo, PluginParamInfo};

use super::instance::{Abi, Planes, Ports, Setup, Told};
use vidcut_media::error::{Error, Result};

const CLAP_EVENT_PARAM_VALUE: u16 = 5;
const CLAP_PARAM_IS_STEPPED: u32 = 1 << 0;
const CLAP_PARAM_IS_HIDDEN: u32 = 1 << 2;
const CLAP_PARAM_IS_READONLY: u32 = 1 << 3;
const CLAP_PARAM_IS_BYPASS: u32 = 1 << 4;
const CLAP_PARAM_RESCAN_VALUES: u32 = 1 << 0;
const CLAP_NAME_SIZE: usize = 256;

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
struct ClapAudioPortInfo {
    id: u32,
    name: [c_char; CLAP_NAME_SIZE],
    flags: u32,
    channel_count: u32,
    port_type: *const c_char,
    in_place_pair: u32,
}

#[repr(C)]
struct ClapPluginAudioPorts {
    count: unsafe extern "C" fn(*const ClapPlugin, bool) -> u32,
    get: unsafe extern "C" fn(*const ClapPlugin, u32, bool, *mut ClapAudioPortInfo) -> bool,
}

#[repr(C)]
struct ClapAudioPortsConfig {
    id: u32,
    name: [c_char; CLAP_NAME_SIZE],
    input_port_count: u32,
    output_port_count: u32,
    has_main_input: bool,
    main_input_channel_count: u32,
    main_input_port_type: *const c_char,
    has_main_output: bool,
    main_output_channel_count: u32,
    main_output_port_type: *const c_char,
}

#[repr(C)]
struct ClapPluginAudioPortsConfig {
    count: unsafe extern "C" fn(*const ClapPlugin) -> u32,
    get: unsafe extern "C" fn(*const ClapPlugin, u32, *mut ClapAudioPortsConfig) -> bool,
    select: unsafe extern "C" fn(*const ClapPlugin, u32) -> bool,
}

#[repr(C)]
struct ClapAudioPortRequest {
    is_input: bool,
    port_index: u32,
    channel_count: u32,
    port_type: *const c_char,
    port_details: *const c_void,
}

#[repr(C)]
struct ClapPluginConfigurableAudioPorts {
    can_apply: unsafe extern "C" fn(*const ClapPlugin, *const ClapAudioPortRequest, u32) -> bool,
    apply: unsafe extern "C" fn(*const ClapPlugin, *const ClapAudioPortRequest, u32) -> bool,
}

#[repr(C)]
struct ClapHostLatency {
    changed: unsafe extern "C" fn(*const ClapHost),
}

#[repr(C)]
struct ClapHostParams {
    rescan: unsafe extern "C" fn(*const ClapHost, u32),
    clear: unsafe extern "C" fn(*const ClapHost, u32, u32),
    request_flush: unsafe extern "C" fn(*const ClapHost),
}

#[repr(C)]
struct ClapHostAudioPorts {
    is_rescan_flag_supported: unsafe extern "C" fn(*const ClapHost, u32) -> bool,
    rescan: unsafe extern "C" fn(*const ClapHost, u32),
}

#[derive(Default)]
struct Asked {
    callback: bool,
    flush: bool,
    told: Told,
}

static HOST_LATENCY: ClapHostLatency = ClapHostLatency {
    changed: host_restart,
};

static HOST_PARAMS: ClapHostParams = ClapHostParams {
    rescan: host_params_rescan,
    clear: host_params_clear,
    request_flush: host_request_flush,
};

static HOST_AUDIO_PORTS: ClapHostAudioPorts = ClapHostAudioPorts {
    is_rescan_flag_supported: host_ports_flag_supported,
    rescan: host_ports_rescan,
};

unsafe extern "C" fn host_get_extension(
    _host: *const ClapHost,
    id: *const c_char,
) -> *const c_void {
    if id.is_null() {
        return ptr::null();
    }
    // SAFETY: `id` is a NUL-terminated extension name passed by the plugin.
    match unsafe { CStr::from_ptr(id) }.to_bytes() {
        b"clap.latency" => &raw const HOST_LATENCY as *const c_void,
        b"clap.params" => &raw const HOST_PARAMS as *const c_void,
        b"clap.audio-ports" => &raw const HOST_AUDIO_PORTS as *const c_void,
        _ => ptr::null(),
    }
}

unsafe fn host_asked(host: *const ClapHost, ask: impl FnOnce(&mut Asked)) {
    // SAFETY: `host_data` points to the `Mutex<Asked>` that lives as long as the plugin.
    let asked = unsafe { &*((*host).host_data as *const Mutex<Asked>) };
    if let Ok(mut asked) = asked.lock() {
        ask(&mut asked);
    }
}

unsafe extern "C" fn host_restart(host: *const ClapHost) {
    // SAFETY: `host` is the live host that the plugin was made with.
    unsafe { host_asked(host, |a| a.told.restart = true) };
}

unsafe extern "C" fn host_request_callback(host: *const ClapHost) {
    // SAFETY: `host` is the live host that the plugin was made with.
    unsafe { host_asked(host, |a| a.callback = true) };
}

unsafe extern "C" fn host_request_flush(host: *const ClapHost) {
    // SAFETY: `host` is the live host that the plugin was made with.
    unsafe { host_asked(host, |a| a.flush = true) };
}

unsafe extern "C" fn host_params_rescan(host: *const ClapHost, flags: u32) {
    // SAFETY: `host` is the live host that the plugin was made with.
    unsafe {
        host_asked(host, |a| {
            a.told.values |= flags & CLAP_PARAM_RESCAN_VALUES != 0;
            a.told.params |= flags & !CLAP_PARAM_RESCAN_VALUES != 0;
        });
    }
}

unsafe extern "C" fn host_params_clear(_host: *const ClapHost, _id: u32, _flags: u32) {}

unsafe extern "C" fn host_ports_flag_supported(_host: *const ClapHost, _flag: u32) -> bool {
    true
}

unsafe extern "C" fn host_ports_rescan(host: *const ClapHost, _flags: u32) {
    // SAFETY: `host` is the live host that the plugin was made with.
    unsafe { host_restart(host) };
}

unsafe extern "C" fn host_noop(_host: *const ClapHost) {}

fn make_host(asked: &Mutex<Asked>) -> Box<ClapHost> {
    Box::new(ClapHost {
        clap_version: CLAP_VERSION,
        host_data: ptr::from_ref(asked).cast_mut().cast(),
        name: c"vidcut".as_ptr(),
        vendor: c"vidcut".as_ptr(),
        url: c"".as_ptr(),
        version: c"0.1.0".as_ptr(),
        get_extension: host_get_extension,
        request_restart: host_restart,
        request_process: host_noop,
        request_callback: host_request_callback,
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
        let parameters =
            ClapInstance::create(&module, &id).map_or_else(|_| Vec::new(), |inst| inst.params());
        found.push(PluginInfo {
            format: PluginFormat::Clap,
            id,
            name,
            vendor,
            category,
            version,
            path: path.to_path_buf(),
            has_editor: false,
            parameters,
        });
    }
    Ok(found)
}

struct ClapInstance {
    plugin: *const ClapPlugin,
    params_ext: *const ClapPluginParams,
    state_ext: *const ClapPluginState,
    latency_ext: *const ClapPluginLatency,
    ports_ext: *const ClapPluginAudioPorts,
    configs_ext: *const ClapPluginAudioPortsConfig,
    configurable_ext: *const ClapPluginConfigurableAudioPorts,
    steady_time: i64,
    active: bool,
    processing: bool,
    _host: Box<ClapHost>,
    asked: Box<Mutex<Asked>>,
    _module: Option<ClapModule>,
}

pub(crate) fn open(path: &Path, id: &str) -> Result<Box<dyn Abi>> {
    let module = ClapModule::open(path)?;
    let mut inst = ClapInstance::create(&module, id)?;
    inst._module = Some(module);
    Ok(Box::new(inst))
}

impl ClapInstance {
    fn create(module: &ClapModule, id: &str) -> Result<Self> {
        let cid = CString::new(id).map_err(|_| Error::Invalid("CLAP id contains NUL".into()))?;
        let asked = Box::new(Mutex::new(Asked::default()));
        let host = make_host(&asked);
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
        // SAFETY: querying an extension of the initialized plugin.
        let ext = |name: &CStr| unsafe { ((*plugin).get_extension)(plugin, name.as_ptr()) };
        Ok(Self {
            plugin,
            params_ext: ext(c"clap.params").cast(),
            state_ext: ext(c"clap.state").cast(),
            latency_ext: ext(c"clap.latency").cast(),
            ports_ext: ext(c"clap.audio-ports").cast(),
            configs_ext: ext(c"clap.audio-ports-config").cast(),
            configurable_ext: ext(c"clap.configurable-audio-ports/1").cast(),
            steady_time: 0,
            active: false,
            processing: false,
            _host: host,
            asked,
            _module: None,
        })
    }

    fn read_ports(&self, is_input: bool) -> Vec<usize> {
        if self.ports_ext.is_null() {
            return Vec::new();
        }
        // SAFETY: counting the audio ports of the inactive plugin.
        let count = unsafe { ((*self.ports_ext).count)(self.plugin, is_input) };
        (0..count)
            .map(|i| {
                // SAFETY: zero-initialized `ClapAudioPortInfo` filled by `get`.
                let mut info: ClapAudioPortInfo = unsafe { std::mem::zeroed() };
                // SAFETY: querying audio port `i` of the inactive plugin.
                let ok = unsafe { ((*self.ports_ext).get)(self.plugin, i, is_input, &mut info) };
                if ok { info.channel_count as usize } else { 0 }
            })
            .collect()
    }

    fn main_channels(&self) -> [Option<usize>; 2] {
        [true, false].map(|is_input| self.read_ports(is_input).first().copied())
    }

    fn select_config(&self, channels: u32) -> bool {
        if self.configs_ext.is_null() {
            return false;
        }
        // SAFETY: counting the audio port configurations of the inactive plugin.
        let count = unsafe { ((*self.configs_ext).count)(self.plugin) };
        (0..count).any(|i| {
            // SAFETY: zero-initialized `ClapAudioPortsConfig` filled by `get`.
            let mut config: ClapAudioPortsConfig = unsafe { std::mem::zeroed() };
            // SAFETY: querying configuration `i` of the inactive plugin, and selecting it.
            unsafe {
                ((*self.configs_ext).get)(self.plugin, i, &mut config)
                    && config.has_main_input
                    && config.has_main_output
                    && config.main_input_channel_count == channels
                    && config.main_output_channel_count == channels
                    && ((*self.configs_ext).select)(self.plugin, config.id)
            }
        })
    }

    fn request_channels(&self, channels: u32) -> bool {
        if self.configurable_ext.is_null() {
            return false;
        }
        let port_type = match channels {
            1 => c"mono".as_ptr(),
            2 => c"stereo".as_ptr(),
            _ => ptr::null(),
        };
        let requests = [true, false].map(|is_input| ClapAudioPortRequest {
            is_input,
            port_index: 0,
            channel_count: channels,
            port_type,
            port_details: ptr::null(),
        });
        let count = requests.len() as u32;
        // SAFETY: asking the inactive plugin for the channels of its main ports.
        unsafe {
            ((*self.configurable_ext).can_apply)(self.plugin, requests.as_ptr(), count)
                && ((*self.configurable_ext).apply)(self.plugin, requests.as_ptr(), count)
        }
    }

    fn flush(&self, event: Option<ClapEventParamValue>) {
        if self.params_ext.is_null() {
            return;
        }
        let mut events: Vec<ClapEventParamValue> = event.into_iter().collect();
        let (in_ev, out_ev) = event_lists(&mut events);
        // SAFETY: handing parameter changes to the plugin between two blocks.
        unsafe { ((*self.params_ext).flush)(self.plugin, &in_ev, &out_ev) };
    }
}

fn event_lists(events: &mut Vec<ClapEventParamValue>) -> (ClapInputEvents, ClapOutputEvents) {
    (
        ClapInputEvents {
            ctx: ptr::from_mut(events).cast(),
            size: in_events_size,
            get: in_events_get,
        },
        ClapOutputEvents {
            ctx: ptr::null_mut(),
            try_push: out_events_push,
        },
    )
}

impl Abi for ClapInstance {
    fn ports(&mut self, _setup: &Setup, channels: usize) -> Result<Ports> {
        let count = channels as u32;
        if self.main_channels() != [Some(channels); 2] && !self.select_config(count) {
            self.request_channels(count);
        }
        Ok(Ports {
            inputs: self.read_ports(true),
            outputs: self.read_ports(false),
        })
    }

    fn activate(&mut self, setup: &Setup) -> Result<()> {
        let most = setup.max_block as u32;
        // SAFETY: activating the inactive CLAP plugin for audio processing.
        if !unsafe { ((*self.plugin).activate)(self.plugin, setup.rate, 1, most) } {
            return Err(Error::Invalid("CLAP activate failed".into()));
        }
        self.active = true;
        // SAFETY: starting audio processing.
        self.processing = unsafe { ((*self.plugin).start_processing)(self.plugin) };
        Ok(())
    }

    fn deactivate(&mut self) {
        // SAFETY: stopping and deactivating the CLAP plugin that was activated.
        unsafe {
            if std::mem::take(&mut self.processing) {
                ((*self.plugin).stop_processing)(self.plugin);
            }
            if std::mem::take(&mut self.active) {
                ((*self.plugin).deactivate)(self.plugin);
            }
        }
    }

    fn clear(&mut self) {
        // SAFETY: calling CLAP `reset`.
        unsafe { ((*self.plugin).reset)(self.plugin) };
        self.steady_time = 0;
    }

    fn latency(&self) -> u32 {
        if self.latency_ext.is_null() {
            return 0;
        }
        // SAFETY: calling `clap.latency.get` on the active plugin.
        unsafe { ((*self.latency_ext).get)(self.plugin) }
    }

    fn params(&self) -> Vec<PluginParamInfo> {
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
            let mut param = PluginParamInfo {
                id: info.id,
                name: c_buf_str(&info.name),
                units: String::new(),
                min: info.min_value,
                max: info.max_value,
                default: info.default_value,
                step_count,
                read_only: info.flags & CLAP_PARAM_IS_READONLY != 0,
                bypass: info.flags & CLAP_PARAM_IS_BYPASS != 0,
                display: String::new(),
            };
            param.display = self.text(&param, param.default);
            out.push(param);
        }
        out
    }

    fn value(&self, id: u32) -> Option<f64> {
        if self.params_ext.is_null() {
            return None;
        }
        let mut value = 0.0;
        // SAFETY: querying current parameter value.
        unsafe { ((*self.params_ext).get_value)(self.plugin, id, &mut value) }.then_some(value)
    }

    fn text(&self, param: &PluginParamInfo, value: f64) -> String {
        if !self.params_ext.is_null() {
            let mut buf = [0 as c_char; 128];
            // SAFETY: formatting parameter value via `clap.params.value_to_text`.
            if unsafe {
                ((*self.params_ext).value_to_text)(
                    self.plugin,
                    param.id,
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

    fn write(&mut self, id: u32, value: f64) {
        self.flush(Some(ClapEventParamValue {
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
        }));
    }

    fn state(&self) -> Vec<u8> {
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

    fn load(&mut self, state: &[u8]) {
        if self.state_ext.is_null() {
            return;
        }
        let mut cur = ReadCursor {
            data: state,
            pos: 0,
        };
        let stream = ClapIStream {
            ctx: &raw mut cur as *mut c_void,
            read: istream_read,
        };
        // SAFETY: loading plugin state from `cur`.
        let _ = unsafe { ((*self.state_ext).load)(self.plugin, &stream) };
    }

    fn process(&mut self, ins: &mut Planes, outs: &mut Planes, frames: usize) -> bool {
        let [inputs, mut outputs] = [ins, outs].map(|planes| {
            (planes.ports().into_iter())
                .map(|(channels, data32)| ClapAudioBuffer {
                    data32,
                    data64: ptr::null_mut(),
                    channel_count: channels as u32,
                    latency: 0,
                    constant_mask: 0,
                })
                .collect::<Vec<_>>()
        });
        let mut events = Vec::new();
        let (in_ev, out_ev) = event_lists(&mut events);
        let proc = ClapProcess {
            steady_time: self.steady_time,
            frames_count: frames as u32,
            transport: ptr::null(),
            audio_inputs: inputs.as_ptr(),
            audio_outputs: outputs.as_mut_ptr(),
            audio_inputs_count: inputs.len() as u32,
            audio_outputs_count: outputs.len() as u32,
            in_events: &in_ev,
            out_events: &out_ev,
        };
        const CLAP_PROCESS_ERROR: i32 = 0;
        // SAFETY: all buffers and event lists live for the `process` call.
        let status = unsafe { ((*self.plugin).process)(self.plugin, &proc) };
        self.steady_time += frames as i64;
        status != CLAP_PROCESS_ERROR
    }

    fn told(&mut self) -> Told {
        let (callback, flush) = self.asked.lock().map_or((false, false), |mut asked| {
            (
                std::mem::take(&mut asked.callback),
                std::mem::take(&mut asked.flush),
            )
        });
        if callback {
            // SAFETY: calling `on_main_thread` from the only thread that calls the plugin.
            unsafe { ((*self.plugin).on_main_thread)(self.plugin) };
        }
        if flush {
            self.flush(None);
        }
        (self.asked.lock())
            .map(|mut asked| std::mem::take(&mut asked.told))
            .unwrap_or_default()
    }
}

impl Drop for ClapInstance {
    fn drop(&mut self) {
        self.deactivate();
        // SAFETY: destroying the inactive CLAP plugin instance.
        unsafe { ((*self.plugin).destroy)(self.plugin) };
    }
}
