#[cfg(windows)]
use std::ffi::CStr;
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use vidcut_project::model::PluginFormat;
use vidcut_project::plugins::{
    PluginInfo, PluginParamInfo, canonical_hex_to_tuid, tuid_to_canonical_hex,
};

use super::instance::{Abi, Planes, Ports, Setup, Told};
use super::native_ui::NativeEditor;
use vidcut_media::error::{Error, Result};

#[cfg(windows)]
const COM_COMPATIBLE: bool = true;
#[cfg(not(windows))]
const COM_COMPATIBLE: bool = false;

pub(crate) type Tuid = [u8; 16];
pub(crate) type TResult = i32;

pub(crate) const K_RESULT_OK: TResult = 0;
#[cfg(windows)]
const K_NO_INTERFACE: TResult = 0x8000_4002_u32 as i32;
#[cfg(not(windows))]
const K_NO_INTERFACE: TResult = -1;
#[cfg(windows)]
const K_NOT_IMPLEMENTED: TResult = 0x8000_4001_u32 as i32;
#[cfg(not(windows))]
const K_NOT_IMPLEMENTED: TResult = 3;
#[cfg(windows)]
const K_INVALID_ARGUMENT: TResult = 0x8007_0057_u32 as i32;
#[cfg(not(windows))]
const K_INVALID_ARGUMENT: TResult = 2;

const fn iid(l1: u32, l2: u32, l3: u32, l4: u32) -> Tuid {
    if COM_COMPATIBLE {
        [
            (l1 & 0xFF) as u8,
            ((l1 >> 8) & 0xFF) as u8,
            ((l1 >> 16) & 0xFF) as u8,
            ((l1 >> 24) & 0xFF) as u8,
            ((l2 >> 16) & 0xFF) as u8,
            ((l2 >> 24) & 0xFF) as u8,
            (l2 & 0xFF) as u8,
            ((l2 >> 8) & 0xFF) as u8,
            ((l3 >> 24) & 0xFF) as u8,
            ((l3 >> 16) & 0xFF) as u8,
            ((l3 >> 8) & 0xFF) as u8,
            (l3 & 0xFF) as u8,
            ((l4 >> 24) & 0xFF) as u8,
            ((l4 >> 16) & 0xFF) as u8,
            ((l4 >> 8) & 0xFF) as u8,
            (l4 & 0xFF) as u8,
        ]
    } else {
        [
            ((l1 >> 24) & 0xFF) as u8,
            ((l1 >> 16) & 0xFF) as u8,
            ((l1 >> 8) & 0xFF) as u8,
            (l1 & 0xFF) as u8,
            ((l2 >> 24) & 0xFF) as u8,
            ((l2 >> 16) & 0xFF) as u8,
            ((l2 >> 8) & 0xFF) as u8,
            (l2 & 0xFF) as u8,
            ((l3 >> 24) & 0xFF) as u8,
            ((l3 >> 16) & 0xFF) as u8,
            ((l3 >> 8) & 0xFF) as u8,
            (l3 & 0xFF) as u8,
            ((l4 >> 24) & 0xFF) as u8,
            ((l4 >> 16) & 0xFF) as u8,
            ((l4 >> 8) & 0xFF) as u8,
            (l4 & 0xFF) as u8,
        ]
    }
}

const IID_FUNKNOWN: Tuid = iid(0x0000_0000, 0x0000_0000, 0xC000_0000, 0x0000_0046);
const IID_IPLUGIN_FACTORY2: Tuid = iid(0x0007_B650, 0xF24B_4C0B, 0xA464_EDB9, 0xF00B_2ABB);
const IID_IPLUGIN_FACTORY3: Tuid = iid(0x4555_A2AB, 0xC123_4E57, 0x9B12_2910, 0x3687_8931);
const IID_ICOMPONENT: Tuid = iid(0xE831_FF31, 0xF2D5_4301, 0x928E_BBEE, 0x2569_7802);
const IID_IAUDIO_PROCESSOR: Tuid = iid(0x4204_3F99, 0xB7DA_453C, 0xA569_E79D, 0x9AAE_C33D);
const IID_IEDIT_CONTROLLER: Tuid = iid(0xDCD7_BBE3, 0x7742_448D, 0xA874_AACC, 0x979C_759E);
const IID_ICONNECTION_POINT: Tuid = iid(0x70A4_156F, 0x6E6E_4026, 0x9891_48BF, 0xAA60_D8D1);
const IID_IHOST_APPLICATION: Tuid = iid(0x58E5_95CC, 0xDB2D_4969, 0x8B6A_AF8C, 0x36A6_64E5);
const IID_ICOMPONENT_HANDLER: Tuid = iid(0x93A0_BEA3, 0x0BD0_45DB, 0x8E89_0B0C, 0xC1E4_6AC6);
const IID_ICOMPONENT_HANDLER2: Tuid = iid(0xF040_B4B3, 0xA360_45EC, 0xABCD_C045, 0xB4D5_A2CC);
const IID_IBSTREAM: Tuid = iid(0xC3BF_6EA2, 0x3099_4EF5, 0x9B6B_F990, 0x1EE3_3E9B);
const IID_IPARAMETER_CHANGES: Tuid = iid(0xA477_9663, 0x0BB6_4A56, 0xB443_84A8, 0x466F_EB9D);
const IID_IPARAM_VALUE_QUEUE: Tuid = iid(0x0126_3A18, 0xED07_4F6F, 0x98C9_D356, 0x4686_F9FD);
#[cfg(windows)]
const IID_IPLUG_FRAME: Tuid = iid(0x367F_AF01, 0xAFA9_4693, 0x8D4D_A2A0, 0xED08_82A3);

const K_AUDIO: i32 = 0;
const K_INPUT: i32 = 0;
const K_OUTPUT: i32 = 1;
const K_REALTIME: i32 = 0;
const K_SAMPLE32: i32 = 0;
const K_IS_READ_ONLY: i32 = 1 << 1;
const K_IS_HIDDEN: i32 = 1 << 4;
const K_IS_BYPASS: i32 = 1 << 16;
const K_RELOAD_COMPONENT: i32 = 1 << 0;
const K_IO_CHANGED: i32 = 1 << 1;
const K_PARAM_VALUES_CHANGED: i32 = 1 << 2;
const K_LATENCY_CHANGED: i32 = 1 << 3;
const K_PARAM_TITLES_CHANGED: i32 = 1 << 4;
const K_PLAYING: u32 = 1 << 1;
const K_TEMPO_VALID: u32 = 1 << 10;
const K_TIME_SIG_VALID: u32 = 1 << 13;
const K_CONT_TIME_VALID: u32 = 1 << 17;
const K_IB_SEEK_SET: i32 = 0;
const K_IB_SEEK_CUR: i32 = 1;
const K_IB_SEEK_END: i32 = 2;

const STATE_MAGIC: &[u8; 4] = b"VCV3";

#[repr(C)]
struct FUnknownVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Tuid, *mut *mut c_void) -> TResult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct FUnknown {
    vtbl: *const FUnknownVtbl,
}

#[repr(C)]
struct PFactoryInfo {
    vendor: [c_char; 64],
    url: [c_char; 256],
    email: [c_char; 128],
    flags: i32,
}

#[repr(C)]
struct PClassInfo {
    cid: Tuid,
    cardinality: i32,
    category: [c_char; 32],
    name: [c_char; 64],
}

#[repr(C)]
struct PClassInfo2 {
    cid: Tuid,
    cardinality: i32,
    category: [c_char; 32],
    name: [c_char; 64],
    class_flags: u32,
    sub_categories: [c_char; 128],
    vendor: [c_char; 64],
    version: [c_char; 64],
    sdk_version: [c_char; 64],
}

#[repr(C)]
struct PClassInfoW {
    cid: Tuid,
    cardinality: i32,
    category: [c_char; 32],
    name: [u16; 64],
    class_flags: u32,
    sub_categories: [c_char; 128],
    vendor: [u16; 64],
    version: [u16; 64],
    sdk_version: [u16; 64],
}

#[repr(C)]
struct IPluginFactoryVtbl {
    base: FUnknownVtbl,
    get_factory_info: unsafe extern "system" fn(*mut c_void, *mut PFactoryInfo) -> TResult,
    count_classes: unsafe extern "system" fn(*mut c_void) -> i32,
    get_class_info: unsafe extern "system" fn(*mut c_void, i32, *mut PClassInfo) -> TResult,
    create_instance:
        unsafe extern "system" fn(*mut c_void, *const u8, *const u8, *mut *mut c_void) -> TResult,
}

#[repr(C)]
struct IPluginFactory2Vtbl {
    base: IPluginFactoryVtbl,
    get_class_info2: unsafe extern "system" fn(*mut c_void, i32, *mut PClassInfo2) -> TResult,
}

#[repr(C)]
struct IPluginFactory3Vtbl {
    base: IPluginFactory2Vtbl,
    get_class_info_unicode:
        unsafe extern "system" fn(*mut c_void, i32, *mut PClassInfoW) -> TResult,
    set_host_context: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
}

#[repr(C)]
struct IPluginBaseVtbl {
    base: FUnknownVtbl,
    initialize: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    terminate: unsafe extern "system" fn(*mut c_void) -> TResult,
}

#[repr(C)]
struct BusInfo {
    media_type: i32,
    direction: i32,
    channel_count: i32,
    name: [u16; 128],
    bus_type: i32,
    flags: u32,
}

#[repr(C)]
struct RoutingInfo {
    media_type: i32,
    bus_index: i32,
    channel: i32,
}

#[repr(C)]
struct IComponentVtbl {
    base: IPluginBaseVtbl,
    get_controller_class_id: unsafe extern "system" fn(*mut c_void, *mut Tuid) -> TResult,
    set_io_mode: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
    get_bus_count: unsafe extern "system" fn(*mut c_void, i32, i32) -> i32,
    get_bus_info: unsafe extern "system" fn(*mut c_void, i32, i32, i32, *mut BusInfo) -> TResult,
    get_routing_info:
        unsafe extern "system" fn(*mut c_void, *mut RoutingInfo, *mut RoutingInfo) -> TResult,
    activate_bus: unsafe extern "system" fn(*mut c_void, i32, i32, i32, u8) -> TResult,
    set_active: unsafe extern "system" fn(*mut c_void, u8) -> TResult,
    set_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    get_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
}

#[repr(C)]
struct ProcessSetup {
    process_mode: i32,
    symbolic_sample_size: i32,
    max_samples_per_block: i32,
    sample_rate: f64,
}

#[repr(C)]
struct AudioBusBuffers {
    num_channels: i32,
    silence_flags: u64,
    channel_buffers: *mut *mut f32,
}

#[repr(C)]
struct Chord {
    key_note: u8,
    root_note: u8,
    chord_mask: i16,
}

#[repr(C)]
struct FrameRate {
    frames_per_second: u32,
    flags: u32,
}

#[repr(C)]
struct ProcessContext {
    state: u32,
    sample_rate: f64,
    project_time_samples: i64,
    system_time: i64,
    continuous_time_samples: i64,
    project_time_music: f64,
    bar_position_music: f64,
    cycle_start_music: f64,
    cycle_end_music: f64,
    tempo: f64,
    time_sig_numerator: i32,
    time_sig_denominator: i32,
    chord: Chord,
    smpte_offset_subframes: i32,
    frame_rate: FrameRate,
    samples_to_next_clock: i32,
}

#[repr(C)]
struct ProcessData {
    process_mode: i32,
    symbolic_sample_size: i32,
    num_samples: i32,
    num_inputs: i32,
    num_outputs: i32,
    inputs: *mut AudioBusBuffers,
    outputs: *mut AudioBusBuffers,
    input_parameter_changes: *mut c_void,
    output_parameter_changes: *mut c_void,
    input_events: *mut c_void,
    output_events: *mut c_void,
    process_context: *mut ProcessContext,
}

#[repr(C)]
struct IAudioProcessorVtbl {
    base: FUnknownVtbl,
    set_bus_arrangements:
        unsafe extern "system" fn(*mut c_void, *mut u64, i32, *mut u64, i32) -> TResult,
    get_bus_arrangement: unsafe extern "system" fn(*mut c_void, i32, i32, *mut u64) -> TResult,
    can_process_sample_size: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
    get_latency_samples: unsafe extern "system" fn(*mut c_void) -> u32,
    setup_processing: unsafe extern "system" fn(*mut c_void, *mut ProcessSetup) -> TResult,
    set_processing: unsafe extern "system" fn(*mut c_void, u8) -> TResult,
    process: unsafe extern "system" fn(*mut c_void, *mut ProcessData) -> TResult,
    get_tail_samples: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct ParameterInfo {
    id: u32,
    title: [u16; 128],
    short_title: [u16; 128],
    units: [u16; 128],
    step_count: i32,
    default_normalized_value: f64,
    unit_id: i32,
    flags: i32,
}

#[repr(C)]
struct IEditControllerVtbl {
    base: IPluginBaseVtbl,
    set_component_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    set_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    get_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    get_parameter_count: unsafe extern "system" fn(*mut c_void) -> i32,
    get_parameter_info: unsafe extern "system" fn(*mut c_void, i32, *mut ParameterInfo) -> TResult,
    get_param_string_by_value:
        unsafe extern "system" fn(*mut c_void, u32, f64, *mut [u16; 128]) -> TResult,
    get_param_value_by_string:
        unsafe extern "system" fn(*mut c_void, u32, *const u16, *mut f64) -> TResult,
    normalized_param_to_plain: unsafe extern "system" fn(*mut c_void, u32, f64) -> f64,
    plain_param_to_normalized: unsafe extern "system" fn(*mut c_void, u32, f64) -> f64,
    get_param_normalized: unsafe extern "system" fn(*mut c_void, u32) -> f64,
    set_param_normalized: unsafe extern "system" fn(*mut c_void, u32, f64) -> TResult,
    set_component_handler: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    create_view: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_void,
}

#[repr(C)]
struct IConnectionPointVtbl {
    base: FUnknownVtbl,
    connect: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    disconnect: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    notify: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
}

#[repr(C)]
struct IHostApplicationVtbl {
    base: FUnknownVtbl,
    get_name: unsafe extern "system" fn(*mut c_void, *mut [u16; 128]) -> TResult,
    create_instance:
        unsafe extern "system" fn(*mut c_void, *mut Tuid, *mut Tuid, *mut *mut c_void) -> TResult,
}

#[repr(C)]
struct IComponentHandlerVtbl {
    base: FUnknownVtbl,
    begin_edit: unsafe extern "system" fn(*mut c_void, u32) -> TResult,
    perform_edit: unsafe extern "system" fn(*mut c_void, u32, f64) -> TResult,
    end_edit: unsafe extern "system" fn(*mut c_void, u32) -> TResult,
    restart_component: unsafe extern "system" fn(*mut c_void, i32) -> TResult,
}

#[repr(C)]
struct IComponentHandler2Vtbl {
    base: FUnknownVtbl,
    set_dirty: unsafe extern "system" fn(*mut c_void, u8) -> TResult,
    request_open_editor: unsafe extern "system" fn(*mut c_void, *const c_char) -> TResult,
    start_group_edit: unsafe extern "system" fn(*mut c_void) -> TResult,
    finish_group_edit: unsafe extern "system" fn(*mut c_void) -> TResult,
}

#[repr(C)]
struct IBStreamVtbl {
    base: FUnknownVtbl,
    read: unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut i32) -> TResult,
    write: unsafe extern "system" fn(*mut c_void, *const c_void, i32, *mut i32) -> TResult,
    seek: unsafe extern "system" fn(*mut c_void, i64, i32, *mut i64) -> TResult,
    tell: unsafe extern "system" fn(*mut c_void, *mut i64) -> TResult,
}

#[repr(C)]
struct IParameterChangesVtbl {
    base: FUnknownVtbl,
    get_parameter_count: unsafe extern "system" fn(*mut c_void) -> i32,
    get_parameter_data: unsafe extern "system" fn(*mut c_void, i32) -> *mut c_void,
    add_parameter_data: unsafe extern "system" fn(*mut c_void, *const u32, *mut i32) -> *mut c_void,
}

#[repr(C)]
struct IParamValueQueueVtbl {
    base: FUnknownVtbl,
    get_parameter_id: unsafe extern "system" fn(*mut c_void) -> u32,
    get_point_count: unsafe extern "system" fn(*mut c_void) -> i32,
    get_point: unsafe extern "system" fn(*mut c_void, i32, *mut i32, *mut f64) -> TResult,
    add_point: unsafe extern "system" fn(*mut c_void, i32, f64, *mut i32) -> TResult,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ViewRect {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) right: i32,
    pub(crate) bottom: i32,
}

#[cfg(windows)]
#[repr(C)]
pub(crate) struct IPlugViewVtbl {
    base: FUnknownVtbl,
    pub(crate) is_platform_type_supported:
        unsafe extern "system" fn(*mut c_void, *const c_char) -> TResult,
    pub(crate) attached:
        unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_char) -> TResult,
    pub(crate) removed: unsafe extern "system" fn(*mut c_void) -> TResult,
    pub(crate) on_wheel: unsafe extern "system" fn(*mut c_void, f32) -> TResult,
    pub(crate) on_key_down: unsafe extern "system" fn(*mut c_void, u16, i16, i16) -> TResult,
    pub(crate) on_key_up: unsafe extern "system" fn(*mut c_void, u16, i16, i16) -> TResult,
    pub(crate) get_size: unsafe extern "system" fn(*mut c_void, *mut ViewRect) -> TResult,
    pub(crate) on_size: unsafe extern "system" fn(*mut c_void, *mut ViewRect) -> TResult,
    pub(crate) on_focus: unsafe extern "system" fn(*mut c_void, u8) -> TResult,
    pub(crate) set_frame: unsafe extern "system" fn(*mut c_void, *mut c_void) -> TResult,
    pub(crate) can_resize: unsafe extern "system" fn(*mut c_void) -> TResult,
    pub(crate) check_size_constraint:
        unsafe extern "system" fn(*mut c_void, *mut ViewRect) -> TResult,
}

#[cfg(windows)]
#[repr(C)]
struct IPlugFrameVtbl {
    base: FUnknownVtbl,
    resize_view: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut ViewRect) -> TResult,
}

#[repr(C)]
struct HostApp {
    vtbl: *const IHostApplicationVtbl,
    refs: AtomicU32,
}

static HOST_APP_VTBL: IHostApplicationVtbl = IHostApplicationVtbl {
    base: FUnknownVtbl {
        query_interface: host_app_qi,
        add_ref: host_app_add_ref,
        release: host_app_release,
    },
    get_name: host_app_get_name,
    create_instance: host_app_create_instance,
};

impl HostApp {
    fn new() -> *mut HostApp {
        Box::into_raw(Box::new(Self {
            vtbl: &HOST_APP_VTBL,
            refs: AtomicU32::new(1),
        }))
    }
}

unsafe extern "system" fn host_app_qi(
    this: *mut c_void,
    iid_ptr: *const Tuid,
    obj: *mut *mut c_void,
) -> TResult {
    if iid_ptr.is_null() || obj.is_null() {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `iid_ptr` points to a 16-byte TUID passed by the plugin.
    let target = unsafe { *iid_ptr };
    if target == IID_FUNKNOWN || target == IID_IHOST_APPLICATION {
        // SAFETY: `this` is a live `HostApp` and `obj` is a valid output pointer.
        unsafe {
            host_app_add_ref(this);
            *obj = this;
        }
        K_RESULT_OK
    } else {
        // SAFETY: `obj` was checked non-null above.
        unsafe { *obj = ptr::null_mut() };
        K_NO_INTERFACE
    }
}

unsafe extern "system" fn host_app_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `HostApp`.
    let app = unsafe { &*(this as *const HostApp) };
    app.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn host_app_release(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `HostApp` allocated with `Box::into_raw`.
    let app = unsafe { &*(this as *const HostApp) };
    let prev = app.refs.fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        // SAFETY: reference count reached zero; this is the sole remaining owner.
        unsafe { drop(Box::from_raw(this as *mut HostApp)) };
    }
    prev.saturating_sub(1)
}

unsafe extern "system" fn host_app_get_name(_this: *mut c_void, name: *mut [u16; 128]) -> TResult {
    if name.is_null() {
        return K_INVALID_ARGUMENT;
    }
    let mut buf = [0u16; 128];
    for (slot, ch) in buf.iter_mut().zip("vidcut".encode_utf16()) {
        *slot = ch;
    }
    // SAFETY: `name` points to a caller-provided 128-u16 buffer.
    unsafe { *name = buf };
    K_RESULT_OK
}

unsafe extern "system" fn host_app_create_instance(
    _this: *mut c_void,
    _cid: *mut Tuid,
    _iid: *mut Tuid,
    obj: *mut *mut c_void,
) -> TResult {
    if !obj.is_null() {
        // SAFETY: `obj` is non-null.
        unsafe { *obj = ptr::null_mut() };
    }
    K_NOT_IMPLEMENTED
}

#[repr(C)]
struct ComponentHandler {
    vtbl: *const IComponentHandlerVtbl,
    vtbl2: *const IComponentHandler2Vtbl,
    refs: AtomicU32,
    inbox: Arc<Mutex<Told>>,
}

static HANDLER_VTBL: IComponentHandlerVtbl = IComponentHandlerVtbl {
    base: FUnknownVtbl {
        query_interface: handler_qi,
        add_ref: handler_add_ref,
        release: handler_release,
    },
    begin_edit: handler_begin_edit,
    perform_edit: handler_perform_edit,
    end_edit: handler_end_edit,
    restart_component: handler_restart_component,
};

static HANDLER2_VTBL: IComponentHandler2Vtbl = IComponentHandler2Vtbl {
    base: FUnknownVtbl {
        query_interface: handler2_qi,
        add_ref: handler2_add_ref,
        release: handler2_release,
    },
    set_dirty: handler2_set_dirty,
    request_open_editor: handler2_request_open_editor,
    start_group_edit: handler2_group_edit,
    finish_group_edit: handler2_group_edit,
};

impl ComponentHandler {
    fn new(inbox: Arc<Mutex<Told>>) -> *mut ComponentHandler {
        Box::into_raw(Box::new(Self {
            vtbl: &HANDLER_VTBL,
            vtbl2: &HANDLER2_VTBL,
            refs: AtomicU32::new(1),
            inbox,
        }))
    }
}

unsafe extern "system" fn handler_qi(
    this: *mut c_void,
    iid_ptr: *const Tuid,
    obj: *mut *mut c_void,
) -> TResult {
    if iid_ptr.is_null() || obj.is_null() {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `iid_ptr` points to a 16-byte TUID.
    let target = unsafe { *iid_ptr };
    if target == IID_FUNKNOWN || target == IID_ICOMPONENT_HANDLER {
        // SAFETY: `this` is a live `ComponentHandler` and `obj` is valid.
        unsafe {
            handler_add_ref(this);
            *obj = this;
        }
        K_RESULT_OK
    } else if target == IID_ICOMPONENT_HANDLER2 {
        // SAFETY: `this` is a live `ComponentHandler` and `obj` is valid.
        unsafe {
            handler_add_ref(this);
            *obj = (&raw mut (*(this as *mut ComponentHandler)).vtbl2).cast();
        }
        K_RESULT_OK
    } else {
        // SAFETY: `obj` is non-null.
        unsafe { *obj = ptr::null_mut() };
        K_NO_INTERFACE
    }
}

unsafe extern "system" fn handler_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `ComponentHandler`.
    let h = unsafe { &*(this as *const ComponentHandler) };
    h.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn handler_release(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `ComponentHandler`.
    let h = unsafe { &*(this as *const ComponentHandler) };
    let prev = h.refs.fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        // SAFETY: reference count reached zero.
        unsafe { drop(Box::from_raw(this as *mut ComponentHandler)) };
    }
    prev.saturating_sub(1)
}

unsafe extern "system" fn handler_begin_edit(_this: *mut c_void, _id: u32) -> TResult {
    K_RESULT_OK
}

unsafe extern "system" fn handler_perform_edit(this: *mut c_void, id: u32, value: f64) -> TResult {
    // SAFETY: `this` is a live `ComponentHandler`.
    let h = unsafe { &*(this as *const ComponentHandler) };
    if let Ok(mut inbox) = h.inbox.lock() {
        inbox.edits.push((id, value));
    }
    K_RESULT_OK
}

unsafe extern "system" fn handler_end_edit(_this: *mut c_void, _id: u32) -> TResult {
    K_RESULT_OK
}

unsafe extern "system" fn handler_restart_component(this: *mut c_void, flags: i32) -> TResult {
    // SAFETY: `this` is a live `ComponentHandler`.
    let h = unsafe { &*(this as *const ComponentHandler) };
    if let Ok(mut inbox) = h.inbox.lock() {
        let told = |flag: i32| flags & flag != 0;
        inbox.restart |= told(K_RELOAD_COMPONENT | K_IO_CHANGED | K_LATENCY_CHANGED);
        inbox.params |= told(K_RELOAD_COMPONENT | K_PARAM_TITLES_CHANGED);
        inbox.values |= told(K_PARAM_VALUES_CHANGED);
    }
    K_RESULT_OK
}

unsafe fn handler_of(this2: *mut c_void) -> *mut c_void {
    // SAFETY: `this2` points to the `vtbl2` field of a live `ComponentHandler`.
    unsafe { this2.byte_sub(std::mem::offset_of!(ComponentHandler, vtbl2)) }
}

unsafe extern "system" fn handler2_qi(
    this2: *mut c_void,
    iid_ptr: *const Tuid,
    obj: *mut *mut c_void,
) -> TResult {
    // SAFETY: `this2` is the second interface of a live `ComponentHandler`.
    unsafe { handler_qi(handler_of(this2), iid_ptr, obj) }
}

unsafe extern "system" fn handler2_add_ref(this2: *mut c_void) -> u32 {
    // SAFETY: `this2` is the second interface of a live `ComponentHandler`.
    unsafe { handler_add_ref(handler_of(this2)) }
}

unsafe extern "system" fn handler2_release(this2: *mut c_void) -> u32 {
    // SAFETY: `this2` is the second interface of a live `ComponentHandler`.
    unsafe { handler_release(handler_of(this2)) }
}

unsafe extern "system" fn handler2_set_dirty(this2: *mut c_void, dirty: u8) -> TResult {
    // SAFETY: `this2` is the second interface of a live `ComponentHandler`.
    let h = unsafe { &*(handler_of(this2) as *const ComponentHandler) };
    if let Ok(mut inbox) = h.inbox.lock() {
        inbox.state |= dirty != 0;
    }
    K_RESULT_OK
}

unsafe extern "system" fn handler2_request_open_editor(
    _this2: *mut c_void,
    _name: *const c_char,
) -> TResult {
    K_NOT_IMPLEMENTED
}

unsafe extern "system" fn handler2_group_edit(_this2: *mut c_void) -> TResult {
    K_RESULT_OK
}

#[repr(C)]
struct MemoryStream {
    vtbl: *const IBStreamVtbl,
    refs: AtomicU32,
    data: Vec<u8>,
    pos: usize,
}

static STREAM_VTBL: IBStreamVtbl = IBStreamVtbl {
    base: FUnknownVtbl {
        query_interface: stream_qi,
        add_ref: stream_add_ref,
        release: stream_release,
    },
    read: stream_read,
    write: stream_write,
    seek: stream_seek,
    tell: stream_tell,
};

impl MemoryStream {
    fn new(data: Vec<u8>) -> *mut MemoryStream {
        Box::into_raw(Box::new(Self {
            vtbl: &STREAM_VTBL,
            refs: AtomicU32::new(1),
            data,
            pos: 0,
        }))
    }
}

unsafe extern "system" fn stream_qi(
    this: *mut c_void,
    iid_ptr: *const Tuid,
    obj: *mut *mut c_void,
) -> TResult {
    if iid_ptr.is_null() || obj.is_null() {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `iid_ptr` points to a 16-byte TUID.
    let target = unsafe { *iid_ptr };
    if target == IID_FUNKNOWN || target == IID_IBSTREAM {
        // SAFETY: `this` is a live `MemoryStream` and `obj` is valid.
        unsafe {
            stream_add_ref(this);
            *obj = this;
        }
        K_RESULT_OK
    } else {
        // SAFETY: `obj` is non-null.
        unsafe { *obj = ptr::null_mut() };
        K_NO_INTERFACE
    }
}

unsafe extern "system" fn stream_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `MemoryStream`.
    let s = unsafe { &*(this as *const MemoryStream) };
    s.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn stream_release(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `MemoryStream`.
    let s = unsafe { &*(this as *const MemoryStream) };
    let prev = s.refs.fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        // SAFETY: reference count reached zero.
        unsafe { drop(Box::from_raw(this as *mut MemoryStream)) };
    }
    prev.saturating_sub(1)
}

unsafe extern "system" fn stream_read(
    this: *mut c_void,
    buffer: *mut c_void,
    num_bytes: i32,
    num_bytes_read: *mut i32,
) -> TResult {
    if buffer.is_null() || num_bytes < 0 {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `this` is a live `MemoryStream` exclusively accessed during stream calls.
    let s = unsafe { &mut *(this as *mut MemoryStream) };
    let avail = s.data.len().saturating_sub(s.pos);
    let take = (num_bytes as usize).min(avail);
    if take > 0 {
        // SAFETY: `buffer` has at least `num_bytes` bytes; `s.data[s.pos..s.pos + take]` is valid.
        unsafe {
            ptr::copy_nonoverlapping(s.data.as_ptr().add(s.pos), buffer as *mut u8, take);
        }
        s.pos += take;
    }
    if !num_bytes_read.is_null() {
        // SAFETY: `num_bytes_read` is a valid caller output pointer.
        unsafe { *num_bytes_read = take as i32 };
    }
    K_RESULT_OK
}

unsafe extern "system" fn stream_write(
    this: *mut c_void,
    buffer: *const c_void,
    num_bytes: i32,
    num_bytes_written: *mut i32,
) -> TResult {
    if buffer.is_null() || num_bytes < 0 {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `this` is a live `MemoryStream`.
    let s = unsafe { &mut *(this as *mut MemoryStream) };
    let count = num_bytes as usize;
    if count > 0 {
        // SAFETY: `buffer` holds `count` readable bytes.
        let slice = unsafe { std::slice::from_raw_parts(buffer as *const u8, count) };
        let end = s.pos + count;
        if end > s.data.len() {
            s.data.resize(end, 0);
        }
        s.data[s.pos..end].copy_from_slice(slice);
        s.pos = end;
    }
    if !num_bytes_written.is_null() {
        // SAFETY: `num_bytes_written` is a valid output pointer.
        unsafe { *num_bytes_written = count as i32 };
    }
    K_RESULT_OK
}

unsafe extern "system" fn stream_seek(
    this: *mut c_void,
    pos: i64,
    mode: i32,
    result: *mut i64,
) -> TResult {
    // SAFETY: `this` is a live `MemoryStream`.
    let s = unsafe { &mut *(this as *mut MemoryStream) };
    let base = match mode {
        K_IB_SEEK_SET => 0i64,
        K_IB_SEEK_CUR => s.pos as i64,
        K_IB_SEEK_END => s.data.len() as i64,
        _ => return K_INVALID_ARGUMENT,
    };
    let next = base.saturating_add(pos).max(0) as usize;
    s.pos = next;
    if !result.is_null() {
        // SAFETY: `result` is a valid output pointer.
        unsafe { *result = s.pos as i64 };
    }
    K_RESULT_OK
}

unsafe extern "system" fn stream_tell(this: *mut c_void, pos: *mut i64) -> TResult {
    if pos.is_null() {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `this` is a live `MemoryStream` and `pos` is non-null.
    unsafe { *pos = (*(this as *const MemoryStream)).pos as i64 };
    K_RESULT_OK
}

#[repr(C)]
struct ParamQueue {
    vtbl: *const IParamValueQueueVtbl,
    id: u32,
    points: Vec<(i32, f64)>,
}

static QUEUE_VTBL: IParamValueQueueVtbl = IParamValueQueueVtbl {
    base: FUnknownVtbl {
        query_interface: queue_qi,
        add_ref: static_add_ref,
        release: static_release,
    },
    get_parameter_id: queue_get_id,
    get_point_count: queue_get_count,
    get_point: queue_get_point,
    add_point: queue_add_point,
};

unsafe extern "system" fn static_add_ref(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn static_release(_this: *mut c_void) -> u32 {
    1
}

unsafe extern "system" fn queue_qi(
    this: *mut c_void,
    iid_ptr: *const Tuid,
    obj: *mut *mut c_void,
) -> TResult {
    if iid_ptr.is_null() || obj.is_null() {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `iid_ptr` points to a 16-byte TUID.
    let target = unsafe { *iid_ptr };
    if target == IID_FUNKNOWN || target == IID_IPARAM_VALUE_QUEUE {
        // SAFETY: `obj` is non-null.
        unsafe { *obj = this };
        K_RESULT_OK
    } else {
        // SAFETY: `obj` is non-null.
        unsafe { *obj = ptr::null_mut() };
        K_NO_INTERFACE
    }
}

unsafe extern "system" fn queue_get_id(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `ParamQueue`.
    unsafe { (*(this as *const ParamQueue)).id }
}

unsafe extern "system" fn queue_get_count(this: *mut c_void) -> i32 {
    // SAFETY: `this` is a live `ParamQueue`.
    unsafe { (*(this as *const ParamQueue)).points.len() as i32 }
}

unsafe extern "system" fn queue_get_point(
    this: *mut c_void,
    index: i32,
    offset: *mut i32,
    value: *mut f64,
) -> TResult {
    // SAFETY: `this` is a live `ParamQueue`.
    let q = unsafe { &*(this as *const ParamQueue) };
    let Ok(i) = usize::try_from(index) else {
        return K_INVALID_ARGUMENT;
    };
    let Some(&(off, val)) = q.points.get(i) else {
        return K_INVALID_ARGUMENT;
    };
    if !offset.is_null() {
        // SAFETY: `offset` is non-null.
        unsafe { *offset = off };
    }
    if !value.is_null() {
        // SAFETY: `value` is non-null.
        unsafe { *value = val };
    }
    K_RESULT_OK
}

unsafe extern "system" fn queue_add_point(
    this: *mut c_void,
    offset: i32,
    value: f64,
    index: *mut i32,
) -> TResult {
    // SAFETY: `this` is a live `ParamQueue`.
    let q = unsafe { &mut *(this as *mut ParamQueue) };
    let at = q.points.len() as i32;
    q.points.push((offset, value));
    if !index.is_null() {
        // SAFETY: `index` is non-null.
        unsafe { *index = at };
    }
    K_RESULT_OK
}

#[repr(C)]
struct ParamChanges {
    vtbl: *const IParameterChangesVtbl,
    #[allow(clippy::vec_box)]
    queues: Vec<Box<ParamQueue>>,
}

static CHANGES_VTBL: IParameterChangesVtbl = IParameterChangesVtbl {
    base: FUnknownVtbl {
        query_interface: changes_qi,
        add_ref: static_add_ref,
        release: static_release,
    },
    get_parameter_count: changes_get_count,
    get_parameter_data: changes_get_data,
    add_parameter_data: changes_add_data,
};

impl ParamChanges {
    fn new() -> Self {
        Self {
            vtbl: &CHANGES_VTBL,
            queues: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.queues.clear();
    }

    fn push(&mut self, id: u32, value: f64) {
        if let Some(q) = self.queues.iter_mut().find(|q| q.id == id) {
            q.points.clear();
            q.points.push((0, value));
        } else {
            self.queues.push(Box::new(ParamQueue {
                vtbl: &QUEUE_VTBL,
                id,
                points: vec![(0, value)],
            }));
        }
    }
}

unsafe extern "system" fn changes_qi(
    this: *mut c_void,
    iid_ptr: *const Tuid,
    obj: *mut *mut c_void,
) -> TResult {
    if iid_ptr.is_null() || obj.is_null() {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `iid_ptr` points to a 16-byte TUID.
    let target = unsafe { *iid_ptr };
    if target == IID_FUNKNOWN || target == IID_IPARAMETER_CHANGES {
        // SAFETY: `obj` is non-null.
        unsafe { *obj = this };
        K_RESULT_OK
    } else {
        // SAFETY: `obj` is non-null.
        unsafe { *obj = ptr::null_mut() };
        K_NO_INTERFACE
    }
}

unsafe extern "system" fn changes_get_count(this: *mut c_void) -> i32 {
    // SAFETY: `this` is a live `ParamChanges`.
    unsafe { (*(this as *const ParamChanges)).queues.len() as i32 }
}

unsafe extern "system" fn changes_get_data(this: *mut c_void, index: i32) -> *mut c_void {
    // SAFETY: `this` is a live `ParamChanges`.
    let c = unsafe { &mut *(this as *mut ParamChanges) };
    usize::try_from(index)
        .ok()
        .and_then(|i| c.queues.get_mut(i))
        .map_or(ptr::null_mut(), |q| {
            q.as_mut() as *mut ParamQueue as *mut c_void
        })
}

unsafe extern "system" fn changes_add_data(
    this: *mut c_void,
    id: *const u32,
    index: *mut i32,
) -> *mut c_void {
    if id.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `this` is a live `ParamChanges` and `id` is non-null.
    let (c, id) = unsafe { (&mut *(this as *mut ParamChanges), *id) };
    if let Some((i, q)) = c.queues.iter_mut().enumerate().find(|(_, q)| q.id == id) {
        if !index.is_null() {
            // SAFETY: `index` is non-null.
            unsafe { *index = i as i32 };
        }
        return q.as_mut() as *mut ParamQueue as *mut c_void;
    }
    let at = c.queues.len();
    c.queues.push(Box::new(ParamQueue {
        vtbl: &QUEUE_VTBL,
        id,
        points: Vec::new(),
    }));
    if !index.is_null() {
        // SAFETY: `index` is non-null.
        unsafe { *index = at as i32 };
    }
    c.queues[at].as_mut() as *mut ParamQueue as *mut c_void
}

#[cfg(windows)]
#[repr(C)]
pub(crate) struct PlugFrame {
    vtbl: *const IPlugFrameVtbl,
    refs: AtomicU32,
    on_resize: Arc<dyn Fn(i32, i32) -> (i32, i32)>,
}

#[cfg(windows)]
static FRAME_VTBL: IPlugFrameVtbl = IPlugFrameVtbl {
    base: FUnknownVtbl {
        query_interface: frame_qi,
        add_ref: frame_add_ref,
        release: frame_release,
    },
    resize_view: frame_resize_view,
};

#[cfg(windows)]
impl PlugFrame {
    pub(crate) fn create(on_resize: impl Fn(i32, i32) -> (i32, i32) + 'static) -> *mut c_void {
        Box::into_raw(Box::new(Self {
            vtbl: &FRAME_VTBL,
            refs: AtomicU32::new(1),
            on_resize: Arc::new(on_resize),
        })) as *mut c_void
    }
}

#[cfg(windows)]
unsafe extern "system" fn frame_qi(
    this: *mut c_void,
    iid_ptr: *const Tuid,
    obj: *mut *mut c_void,
) -> TResult {
    if iid_ptr.is_null() || obj.is_null() {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `iid_ptr` points to a 16-byte TUID.
    let target = unsafe { *iid_ptr };
    if target == IID_FUNKNOWN || target == IID_IPLUG_FRAME {
        // SAFETY: `this` is a live `PlugFrame` and `obj` is non-null.
        unsafe {
            frame_add_ref(this);
            *obj = this;
        }
        K_RESULT_OK
    } else {
        // SAFETY: `obj` is non-null.
        unsafe { *obj = ptr::null_mut() };
        K_NO_INTERFACE
    }
}

#[cfg(windows)]
unsafe extern "system" fn frame_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `PlugFrame`.
    let f = unsafe { &*(this as *const PlugFrame) };
    f.refs.fetch_add(1, Ordering::Relaxed) + 1
}

#[cfg(windows)]
unsafe extern "system" fn frame_release(this: *mut c_void) -> u32 {
    // SAFETY: `this` is a live `PlugFrame`.
    let f = unsafe { &*(this as *const PlugFrame) };
    let prev = f.refs.fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        // SAFETY: reference count reached zero.
        unsafe { drop(Box::from_raw(this as *mut PlugFrame)) };
    }
    prev.saturating_sub(1)
}

#[cfg(windows)]
unsafe extern "system" fn frame_resize_view(
    this: *mut c_void,
    view: *mut c_void,
    new_size: *mut ViewRect,
) -> TResult {
    if this.is_null() || new_size.is_null() {
        return K_INVALID_ARGUMENT;
    }
    // SAFETY: `this` is a live `PlugFrame` and `new_size` is valid.
    let (on_resize, rect) = unsafe {
        let frame = &*(this as *const PlugFrame);
        (Arc::clone(&frame.on_resize), *new_size)
    };
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    let (cw, ch) = on_resize(w, h);
    if !view.is_null() {
        // SAFETY: `view` is an `IPlugView` pointer supplied by the plugin.
        unsafe {
            let vtbl = *(view as *const *const IPlugViewVtbl);
            let mut r = ViewRect {
                left: 0,
                top: 0,
                right: cw,
                bottom: ch,
            };
            ((*vtbl).on_size)(view, &mut r);
        }
    }
    K_RESULT_OK
}

pub(crate) unsafe fn com_release(ptr: *mut c_void) {
    if !ptr.is_null() {
        // SAFETY: `ptr` is a valid COM `FUnknown` interface pointer.
        unsafe {
            let vtbl = (*(ptr as *const FUnknown)).vtbl;
            ((*vtbl).release)(ptr);
        }
    }
}

unsafe fn com_query(ptr: *mut c_void, target: &Tuid) -> *mut c_void {
    if ptr.is_null() {
        return ptr::null_mut();
    }
    let mut out = ptr::null_mut();
    // SAFETY: `ptr` is a valid COM `FUnknown` interface pointer.
    let res = unsafe {
        let vtbl = (*(ptr as *const FUnknown)).vtbl;
        ((*vtbl).query_interface)(ptr, target, &mut out)
    };
    if res == K_RESULT_OK {
        out
    } else {
        ptr::null_mut()
    }
}

fn c_str(chars: &[c_char]) -> String {
    let bytes: Vec<u8> = chars
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

fn utf16_str(chars: &[u16]) -> String {
    let end = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
    String::from_utf16_lossy(&chars[..end]).trim().to_string()
}

pub(crate) fn resolve_binary(bundle_or_file: &Path) -> Option<PathBuf> {
    if bundle_or_file.is_file() {
        return Some(bundle_or_file.to_path_buf());
    }
    if !bundle_or_file.is_dir() {
        return None;
    }
    #[cfg(windows)]
    {
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64-win"
        } else {
            "x86_64-win"
        };
        let dir = bundle_or_file.join("Contents").join(arch);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && p.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("vst3"))
                {
                    return Some(p);
                }
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        let dir = bundle_or_file.join("Contents").join("MacOS");
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let arch = if cfg!(target_arch = "aarch64") {
            "aarch64-linux"
        } else {
            "x86_64-linux"
        };
        let dir = bundle_or_file.join("Contents").join(arch);
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("so")) {
                    return Some(p);
                }
            }
        }
        None
    }
}

struct Module {
    #[cfg(windows)]
    lib: libloading::Library,
    #[cfg(target_os = "macos")]
    bundle: *mut c_void,
    #[cfg(not(any(windows, target_os = "macos")))]
    handle: *mut c_void,
    factory: *mut c_void,
    initialized: bool,
}

impl Module {
    fn open(path: &Path) -> Result<Self> {
        #[cfg(windows)]
        {
            let bin = resolve_binary(path)
                .ok_or_else(|| Error::Missing(format!("no VST3 binary in {}", path.display())))?;
            // SAFETY: loading a third-party VST3 DLL inside the isolated worker process.
            let lib = unsafe { libloading::Library::new(&bin) }
                .map_err(|e| Error::Invalid(format!("loading {}: {e}", bin.display())))?;
            let initialized = {
                // SAFETY: looking up optional VST3 Windows entrypoint `InitDll`.
                let init: std::result::Result<
                    libloading::Symbol<'_, unsafe extern "C" fn() -> bool>,
                    _,
                > = unsafe { lib.get(b"InitDll\0") };
                match init {
                    Ok(f) => {
                        // SAFETY: invoking VST3 `InitDll` once on module load.
                        if !unsafe { f() } {
                            return Err(Error::Invalid("VST3 InitDll returned false".into()));
                        }
                        true
                    }
                    Err(_) => false,
                }
            };
            let mut module = Self {
                lib,
                factory: ptr::null_mut(),
                initialized,
            };
            // SAFETY: looking up mandatory VST3 entrypoint `GetPluginFactory`.
            let get_factory: libloading::Symbol<'_, unsafe extern "C" fn() -> *mut c_void> =
                unsafe { module.lib.get(b"GetPluginFactory\0") }.map_err(|e| {
                    Error::Invalid(format!(
                        "missing GetPluginFactory in {}: {e}",
                        bin.display()
                    ))
                })?;
            // SAFETY: invoking VST3 `GetPluginFactory`.
            let factory = unsafe { get_factory() };
            if factory.is_null() {
                return Err(Error::Invalid("GetPluginFactory returned null".into()));
            }
            module.factory = factory;
            Ok(module)
        }
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::ffi::OsStrExt;
            #[link(name = "CoreFoundation", kind = "framework")]
            unsafe extern "C" {
                fn CFURLCreateFromFileSystemRepresentation(
                    allocator: *const c_void,
                    buffer: *const u8,
                    buf_len: isize,
                    is_directory: u8,
                ) -> *mut c_void;
                fn CFBundleCreate(allocator: *const c_void, bundle_url: *mut c_void)
                -> *mut c_void;
                fn CFBundleLoadExecutable(bundle: *mut c_void) -> u8;
                fn CFBundleGetFunctionPointerForName(
                    bundle: *mut c_void,
                    fn_name: *const c_void,
                ) -> *mut c_void;
                fn CFStringCreateWithCString(
                    allocator: *const c_void,
                    c_str: *const c_char,
                    encoding: u32,
                ) -> *mut c_void;
                fn CFRelease(cf: *const c_void);
            }
            const UTF8: u32 = 0x0800_0100;
            let bytes = path.as_os_str().as_bytes();
            // SAFETY: creating CFURL and CFBundle for a VST3 bundle on macOS.
            let mut module = unsafe {
                let url = CFURLCreateFromFileSystemRepresentation(
                    ptr::null(),
                    bytes.as_ptr(),
                    bytes.len() as isize,
                    u8::from(path.is_dir()),
                );
                if url.is_null() {
                    return Err(Error::Invalid(format!("bad path {}", path.display())));
                }
                let bundle = CFBundleCreate(ptr::null(), url);
                CFRelease(url);
                if bundle.is_null() || CFBundleLoadExecutable(bundle) == 0 {
                    if !bundle.is_null() {
                        CFRelease(bundle);
                    }
                    return Err(Error::Invalid(format!("loading {}", path.display())));
                }
                let s = CFStringCreateWithCString(ptr::null(), c"bundleEntry".as_ptr(), UTF8);
                let entry = CFBundleGetFunctionPointerForName(bundle, s);
                if !s.is_null() {
                    CFRelease(s);
                }
                let initialized = if !entry.is_null() {
                    let f: unsafe extern "C" fn(*mut c_void) -> bool = std::mem::transmute(entry);
                    if !f(bundle) {
                        CFRelease(bundle);
                        return Err(Error::Invalid("VST3 bundleEntry returned false".into()));
                    }
                    true
                } else {
                    false
                };
                Self {
                    bundle,
                    factory: ptr::null_mut(),
                    initialized,
                }
            };
            // SAFETY: looking up and calling VST3 `GetPluginFactory` on the loaded CFBundle.
            let factory = unsafe {
                let s = CFStringCreateWithCString(ptr::null(), c"GetPluginFactory".as_ptr(), UTF8);
                let gf = CFBundleGetFunctionPointerForName(module.bundle, s);
                if !s.is_null() {
                    CFRelease(s);
                }
                if gf.is_null() {
                    return Err(Error::Invalid("missing GetPluginFactory".into()));
                }
                let get_factory: unsafe extern "C" fn() -> *mut c_void = std::mem::transmute(gf);
                let factory = get_factory();
                if factory.is_null() {
                    return Err(Error::Invalid("GetPluginFactory returned null".into()));
                }
                factory
            };
            module.factory = factory;
            Ok(module)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            use std::ffi::CString;
            use std::os::unix::ffi::OsStrExt;
            let bin = resolve_binary(path)
                .ok_or_else(|| Error::Missing(format!("no VST3 binary in {}", path.display())))?;
            let cpath = CString::new(bin.as_os_str().as_bytes())
                .map_err(|_| Error::Invalid("plugin path contains NUL".into()))?;
            // SAFETY: loading a Linux VST3 shared object inside the isolated worker process.
            let handle =
                unsafe { libc::dlopen(cpath.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            if handle.is_null() {
                return Err(Error::Invalid(format!(
                    "dlopen failed for {}",
                    bin.display()
                )));
            }
            // SAFETY: looking up optional VST3 Linux entrypoint `ModuleEntry`.
            let entry = unsafe { libc::dlsym(handle, c"ModuleEntry".as_ptr()) };
            let initialized = if !entry.is_null() {
                // SAFETY: `ModuleEntry` takes the `dlopen` handle and returns bool.
                let f: unsafe extern "C" fn(*mut c_void) -> bool =
                    unsafe { std::mem::transmute(entry) };
                // SAFETY: invoking VST3 `ModuleEntry` once on load.
                if !unsafe { f(handle) } {
                    // SAFETY: unloading failed module handle.
                    unsafe { libc::dlclose(handle) };
                    return Err(Error::Invalid("VST3 ModuleEntry returned false".into()));
                }
                true
            } else {
                false
            };
            let mut module = Self {
                handle,
                factory: ptr::null_mut(),
                initialized,
            };
            // SAFETY: looking up mandatory VST3 entrypoint `GetPluginFactory`.
            let gf = unsafe { libc::dlsym(module.handle, c"GetPluginFactory".as_ptr()) };
            if gf.is_null() {
                return Err(Error::Invalid("missing GetPluginFactory".into()));
            }
            // SAFETY: `GetPluginFactory` returns `*mut c_void` (IPluginFactory).
            let get_factory: unsafe extern "C" fn() -> *mut c_void =
                unsafe { std::mem::transmute(gf) };
            // SAFETY: invoking `GetPluginFactory`.
            let factory = unsafe { get_factory() };
            if factory.is_null() {
                return Err(Error::Invalid("GetPluginFactory returned null".into()));
            }
            module.factory = factory;
            Ok(module)
        }
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: releasing the COM `IPluginFactory` reference before module teardown.
        unsafe { com_release(self.factory) };
        if self.initialized {
            #[cfg(windows)]
            {
                // SAFETY: looking up optional `ExitDll` before library unload.
                if let Ok(f) =
                    unsafe { self.lib.get::<unsafe extern "C" fn() -> bool>(b"ExitDll\0") }
                {
                    // SAFETY: invoking VST3 `ExitDll` once before unload.
                    let _ = unsafe { f() };
                }
            }
            #[cfg(target_os = "macos")]
            {
                #[link(name = "CoreFoundation", kind = "framework")]
                unsafe extern "C" {
                    fn CFBundleGetFunctionPointerForName(
                        bundle: *mut c_void,
                        fn_name: *const c_void,
                    ) -> *mut c_void;
                    fn CFStringCreateWithCString(
                        allocator: *const c_void,
                        c_str: *const c_char,
                        encoding: u32,
                    ) -> *mut c_void;
                    fn CFRelease(cf: *const c_void);
                }
                const UTF8: u32 = 0x0800_0100;
                // SAFETY: invoking `bundleExit` if exported.
                unsafe {
                    let s = CFStringCreateWithCString(ptr::null(), c"bundleExit".as_ptr(), UTF8);
                    let f = CFBundleGetFunctionPointerForName(self.bundle, s);
                    if !s.is_null() {
                        CFRelease(s);
                    }
                    if !f.is_null() {
                        let exit_fn: unsafe extern "C" fn() -> bool = std::mem::transmute(f);
                        let _ = exit_fn();
                    }
                }
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                // SAFETY: invoking `ModuleExit` if exported before `dlclose`.
                unsafe {
                    let f = libc::dlsym(self.handle, c"ModuleExit".as_ptr());
                    if !f.is_null() {
                        let exit_fn: unsafe extern "C" fn() -> bool = std::mem::transmute(f);
                        let _ = exit_fn();
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            #[link(name = "CoreFoundation", kind = "framework")]
            unsafe extern "C" {
                fn CFRelease(cf: *const c_void);
            }
            // SAFETY: releasing the CFBundle retained at open.
            unsafe { CFRelease(self.bundle) };
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            // SAFETY: closing the `dlopen` handle on Linux.
            unsafe { libc::dlclose(self.handle) };
        }
    }
}

fn is_audio_effect_subcat(sub: &str) -> bool {
    if sub.is_empty() {
        return true;
    }
    let parts: Vec<&str> = sub.split('|').collect();
    let has_fx = parts.iter().any(|p| p.eq_ignore_ascii_case("fx"));
    let has_instrument = parts
        .iter()
        .any(|p| p.eq_ignore_ascii_case("instrument") || p.eq_ignore_ascii_case("synth"));
    has_fx || !has_instrument
}

pub(crate) fn scan_module(path: &Path) -> Result<Vec<PluginInfo>> {
    let module = Module::open(path)?;
    // SAFETY: `module.factory` is a valid `IPluginFactory`.
    let f_vtbl = unsafe { *(module.factory as *const *const IPluginFactoryVtbl) };
    let mut finfo: PFactoryInfo = unsafe { std::mem::zeroed() };
    // SAFETY: querying factory vendor info.
    let factory_vendor =
        if unsafe { ((*f_vtbl).get_factory_info)(module.factory, &mut finfo) } == K_RESULT_OK {
            c_str(&finfo.vendor)
        } else {
            String::new()
        };
    // SAFETY: querying optional `IPluginFactory2` and `IPluginFactory3`.
    let f2 = unsafe { com_query(module.factory, &IID_IPLUGIN_FACTORY2) };
    // SAFETY: querying optional `IPluginFactory3`.
    let f3 = unsafe { com_query(module.factory, &IID_IPLUGIN_FACTORY3) };
    let host_app = HostApp::new();
    if !f3.is_null() {
        // SAFETY: passing host application context to `IPluginFactory3`.
        unsafe {
            let vtbl = *(f3 as *const *const IPluginFactory3Vtbl);
            ((*vtbl).set_host_context)(f3, host_app as *mut c_void);
        }
    }
    // SAFETY: counting exported VST3 classes.
    let count = unsafe { ((*f_vtbl).count_classes)(module.factory) };
    let mut found = Vec::new();
    for i in 0..count.max(0) {
        let (cid, category, name, sub_categories, vendor, version) = if !f3.is_null() {
            // SAFETY: zero-initialized `PClassInfoW` filled by `getClassInfoUnicode`.
            let mut info: PClassInfoW = unsafe { std::mem::zeroed() };
            // SAFETY: querying class `i` via `IPluginFactory3`.
            let ok = unsafe {
                let vtbl = *(f3 as *const *const IPluginFactory3Vtbl);
                ((*vtbl).get_class_info_unicode)(f3, i, &mut info)
            };
            if ok != K_RESULT_OK {
                continue;
            }
            (
                info.cid,
                c_str(&info.category),
                utf16_str(&info.name),
                c_str(&info.sub_categories),
                utf16_str(&info.vendor),
                utf16_str(&info.version),
            )
        } else if !f2.is_null() {
            // SAFETY: zero-initialized `PClassInfo2` filled by `getClassInfo2`.
            let mut info: PClassInfo2 = unsafe { std::mem::zeroed() };
            // SAFETY: querying class `i` via `IPluginFactory2`.
            let ok = unsafe {
                let vtbl = *(f2 as *const *const IPluginFactory2Vtbl);
                ((*vtbl).get_class_info2)(f2, i, &mut info)
            };
            if ok != K_RESULT_OK {
                continue;
            }
            (
                info.cid,
                c_str(&info.category),
                c_str(&info.name),
                c_str(&info.sub_categories),
                c_str(&info.vendor),
                c_str(&info.version),
            )
        } else {
            // SAFETY: zero-initialized `PClassInfo` filled by `getClassInfo`.
            let mut info: PClassInfo = unsafe { std::mem::zeroed() };
            // SAFETY: querying class `i` via `IPluginFactory`.
            if unsafe { ((*f_vtbl).get_class_info)(module.factory, i, &mut info) } != K_RESULT_OK {
                continue;
            }
            (
                info.cid,
                c_str(&info.category),
                c_str(&info.name),
                String::new(),
                String::new(),
                String::new(),
            )
        };
        if category != "Audio Module Class" || !is_audio_effect_subcat(&sub_categories) {
            continue;
        }
        let id = tuid_to_canonical_hex(&cid, COM_COMPATIBLE);
        let vendor = if vendor.is_empty() {
            factory_vendor.clone()
        } else {
            vendor
        };
        let (parameters, has_editor) = match Vst3Instance::create(&module, &cid) {
            Ok(inst) => (inst.params(), inst.has_editor()),
            Err(_) => (Vec::new(), false),
        };
        found.push(PluginInfo {
            format: PluginFormat::Vst3,
            id,
            name,
            vendor,
            category: sub_categories,
            version,
            path: path.to_path_buf(),
            has_editor,
            parameters,
        });
    }
    // SAFETY: releasing COM pointers acquired during scan.
    unsafe {
        com_release(f3);
        com_release(f2);
        com_release(host_app as *mut c_void);
    }
    Ok(found)
}

fn speaker_arrangement(channels: u16) -> u64 {
    match channels {
        1 => 1 << 19,
        2 => 0x03,
        3 => 0x07,
        4 => 0x33,
        5 => 0x37,
        6 => 0x3F,
        7 => 0xC37,
        8 => 0xC3F,
        n => {
            let mut mask = 0u64;
            for i in 0..usize::from(n).min(64) {
                mask |= 1u64 << i;
            }
            mask
        }
    }
}

pub(crate) struct Vst3View {
    pub(crate) ptr: *mut c_void,
}

#[cfg(windows)]
impl Vst3View {
    pub(crate) fn is_platform_supported(&self, platform: &CStr) -> bool {
        // SAFETY: `self.ptr` is a live `IPlugView`.
        unsafe {
            let vtbl = *(self.ptr as *const *const IPlugViewVtbl);
            ((*vtbl).is_platform_type_supported)(self.ptr, platform.as_ptr()) == K_RESULT_OK
        }
    }

    pub(crate) fn get_size(&self) -> ViewRect {
        let mut rect = ViewRect::default();
        // SAFETY: `self.ptr` is a live `IPlugView`.
        unsafe {
            let vtbl = *(self.ptr as *const *const IPlugViewVtbl);
            ((*vtbl).get_size)(self.ptr, &mut rect);
        }
        rect
    }

    pub(crate) fn set_frame(&self, frame: *mut c_void) {
        // SAFETY: `self.ptr` is a live `IPlugView` and `frame` is a live `IPlugFrame`.
        unsafe {
            let vtbl = *(self.ptr as *const *const IPlugViewVtbl);
            ((*vtbl).set_frame)(self.ptr, frame);
        }
    }

    pub(crate) fn attached(&self, parent: *mut c_void, platform: &CStr) -> bool {
        // SAFETY: `self.ptr` is a live `IPlugView` and `parent` is a valid OS handle.
        unsafe {
            let vtbl = *(self.ptr as *const *const IPlugViewVtbl);
            ((*vtbl).attached)(self.ptr, parent, platform.as_ptr()) == K_RESULT_OK
        }
    }

    pub(crate) fn removed(&self) {
        // SAFETY: `self.ptr` is a live `IPlugView`.
        unsafe {
            let vtbl = *(self.ptr as *const *const IPlugViewVtbl);
            ((*vtbl).removed)(self.ptr);
        }
    }

    pub(crate) fn on_size(&self, mut rect: ViewRect) {
        // SAFETY: `self.ptr` is a live `IPlugView`.
        unsafe {
            let vtbl = *(self.ptr as *const *const IPlugViewVtbl);
            ((*vtbl).on_size)(self.ptr, &mut rect);
        }
    }
}

impl Drop for Vst3View {
    fn drop(&mut self) {
        // SAFETY: releasing the COM `IPlugView`.
        unsafe { com_release(self.ptr) };
    }
}

struct Vst3Instance {
    host_app: *mut HostApp,
    handler: *mut ComponentHandler,
    inbox: Arc<Mutex<Told>>,
    component: *mut c_void,
    processor: *mut c_void,
    controller: *mut c_void,
    separate_controller: bool,
    connected: bool,
    comp_cp: *mut c_void,
    ctrl_cp: *mut c_void,
    rate: f64,
    param_changes: Box<ParamChanges>,
    out_changes: Box<ParamChanges>,
    project_samples: i64,
    active: bool,
    _module: Option<Module>,
}

pub(crate) fn open(path: &Path, id: &str) -> Result<Box<dyn Abi>> {
    let cid = canonical_hex_to_tuid(id, COM_COMPATIBLE)
        .ok_or_else(|| Error::Invalid(format!("invalid VST3 id: {id}")))?;
    let module = Module::open(path)?;
    let mut inst = Vst3Instance::create(&module, &cid)?;
    inst._module = Some(module);
    Ok(Box::new(inst))
}

impl Vst3Instance {
    fn create(module: &Module, cid: &Tuid) -> Result<Self> {
        let host_app = HostApp::new();
        let inbox = Arc::new(Mutex::new(Told::default()));
        let handler = ComponentHandler::new(Arc::clone(&inbox));
        // SAFETY: `module.factory` is a live `IPluginFactory`.
        let f_vtbl = unsafe { *(module.factory as *const *const IPluginFactoryVtbl) };
        let mut component = ptr::null_mut();
        // SAFETY: creating `IComponent` instance for `cid`.
        let res = unsafe {
            ((*f_vtbl).create_instance)(
                module.factory,
                cid.as_ptr(),
                IID_ICOMPONENT.as_ptr(),
                &mut component,
            )
        };
        if res != K_RESULT_OK || component.is_null() {
            // SAFETY: cleaning up host objects on creation failure.
            unsafe {
                com_release(handler as *mut c_void);
                com_release(host_app as *mut c_void);
            }
            return Err(Error::Invalid("failed to create VST3 component".into()));
        }
        // SAFETY: `component` is a live `IComponent`.
        let comp_vtbl = unsafe { *(component as *const *const IComponentVtbl) };
        // SAFETY: initializing component with host application context.
        if unsafe { ((*comp_vtbl).base.initialize)(component, host_app as *mut c_void) }
            != K_RESULT_OK
        {
            // SAFETY: releasing component and host objects on init failure.
            unsafe {
                com_release(component);
                com_release(handler as *mut c_void);
                com_release(host_app as *mut c_void);
            }
            return Err(Error::Invalid("failed to initialize VST3 component".into()));
        }
        // SAFETY: querying `IAudioProcessor` from `component`.
        let processor = unsafe { com_query(component, &IID_IAUDIO_PROCESSOR) };
        if processor.is_null() {
            // SAFETY: terminating and releasing component when `IAudioProcessor` is absent.
            unsafe {
                ((*comp_vtbl).base.terminate)(component);
                com_release(component);
                com_release(handler as *mut c_void);
                com_release(host_app as *mut c_void);
            }
            return Err(Error::Invalid("VST3 plugin has no IAudioProcessor".into()));
        }
        // SAFETY: querying `IEditController` directly on component (single-component plugins).
        let mut controller = unsafe { com_query(component, &IID_IEDIT_CONTROLLER) };
        let mut separate_controller = false;
        if controller.is_null() {
            let mut ctrl_cid: Tuid = [0; 16];
            // SAFETY: querying separate controller class ID.
            if unsafe { ((*comp_vtbl).get_controller_class_id)(component, &mut ctrl_cid) }
                == K_RESULT_OK
                && ctrl_cid != [0; 16]
            {
                let mut created = ptr::null_mut();
                // SAFETY: instantiating separate `IEditController`.
                if unsafe {
                    ((*f_vtbl).create_instance)(
                        module.factory,
                        ctrl_cid.as_ptr(),
                        IID_IEDIT_CONTROLLER.as_ptr(),
                        &mut created,
                    )
                } == K_RESULT_OK
                    && !created.is_null()
                {
                    // SAFETY: initializing separate `IEditController`.
                    let ctrl_vtbl = unsafe { *(created as *const *const IEditControllerVtbl) };
                    if unsafe { ((*ctrl_vtbl).base.initialize)(created, host_app as *mut c_void) }
                        == K_RESULT_OK
                    {
                        controller = created;
                        separate_controller = true;
                    } else {
                        // SAFETY: releasing controller that failed to initialize.
                        unsafe { com_release(created) };
                    }
                }
            }
        }
        let mut comp_cp = ptr::null_mut();
        let mut ctrl_cp = ptr::null_mut();
        let mut connected = false;
        if !controller.is_null() {
            // SAFETY: setting our `IComponentHandler` on the controller.
            unsafe {
                let ctrl_vtbl = *(controller as *const *const IEditControllerVtbl);
                ((*ctrl_vtbl).set_component_handler)(controller, handler as *mut c_void);
            }
            if separate_controller {
                // SAFETY: querying `IConnectionPoint` on component and controller.
                comp_cp = unsafe { com_query(component, &IID_ICONNECTION_POINT) };
                // SAFETY: querying `IConnectionPoint` on controller.
                ctrl_cp = unsafe { com_query(controller, &IID_ICONNECTION_POINT) };
                if !comp_cp.is_null() && !ctrl_cp.is_null() {
                    // SAFETY: connecting component and controller connection points.
                    unsafe {
                        let a = *(comp_cp as *const *const IConnectionPointVtbl);
                        let b = *(ctrl_cp as *const *const IConnectionPointVtbl);
                        let _ = ((*a).connect)(comp_cp, ctrl_cp);
                        let _ = ((*b).connect)(ctrl_cp, comp_cp);
                    }
                    connected = true;
                }
                let stream = MemoryStream::new(Vec::new());
                // SAFETY: syncing initial component state into separate controller.
                unsafe {
                    if ((*comp_vtbl).get_state)(component, stream as *mut c_void) == K_RESULT_OK {
                        (*stream).pos = 0;
                        let ctrl_vtbl = *(controller as *const *const IEditControllerVtbl);
                        let _ =
                            ((*ctrl_vtbl).set_component_state)(controller, stream as *mut c_void);
                    }
                    com_release(stream as *mut c_void);
                }
            }
        }
        let inst = Self {
            host_app,
            handler,
            inbox,
            component,
            processor,
            controller,
            separate_controller,
            connected,
            comp_cp,
            ctrl_cp,
            rate: 0.0,
            param_changes: Box::new(ParamChanges::new()),
            out_changes: Box::new(ParamChanges::new()),
            project_samples: 0,
            active: false,
            _module: None,
        };
        // SAFETY: checking 32-bit float sample support.
        let floats = unsafe {
            let vtbl = *(inst.processor as *const *const IAudioProcessorVtbl);
            ((*vtbl).can_process_sample_size)(inst.processor, K_SAMPLE32)
        };
        if floats != K_RESULT_OK {
            return Err(Error::Invalid(
                "VST3 plugin does not support 32-bit float audio".into(),
            ));
        }
        Ok(inst)
    }

    fn arrangements(&self, direction: i32) -> Vec<u64> {
        // SAFETY: `self.component` and `self.processor` are live COM interfaces.
        unsafe {
            let comp_vtbl = *(self.component as *const *const IComponentVtbl);
            let proc_vtbl = *(self.processor as *const *const IAudioProcessorVtbl);
            let buses = ((*comp_vtbl).get_bus_count)(self.component, K_AUDIO, direction);
            (0..buses.max(0))
                .map(|i| {
                    let mut speakers = 0u64;
                    let _ = ((*proc_vtbl).get_bus_arrangement)(
                        self.processor,
                        direction,
                        i,
                        &mut speakers,
                    );
                    speakers
                })
                .collect()
        }
    }

    fn arrange(&self, main: u64) -> bool {
        let [mut ins, mut outs] = [K_INPUT, K_OUTPUT].map(|direction| {
            let mut buses = self.arrangements(direction);
            if let Some(first) = buses.first_mut() {
                *first = main;
            }
            buses
        });
        // SAFETY: proposing one arrangement for each bus of the inactive processor.
        unsafe {
            let vtbl = *(self.processor as *const *const IAudioProcessorVtbl);
            ((*vtbl).set_bus_arrangements)(
                self.processor,
                ins.as_mut_ptr(),
                ins.len() as i32,
                outs.as_mut_ptr(),
                outs.len() as i32,
            ) == K_RESULT_OK
        }
    }

    fn set_processing(&self, on: bool) {
        // SAFETY: `self.processor` is a live `IAudioProcessor` of an active component.
        unsafe {
            let vtbl = *(self.processor as *const *const IAudioProcessorVtbl);
            let _ = ((*vtbl).set_processing)(self.processor, u8::from(on));
        }
    }

    fn set_active(&self, on: bool) -> bool {
        // SAFETY: `self.component` is a live `IComponent`.
        unsafe {
            let vtbl = *(self.component as *const *const IComponentVtbl);
            ((*vtbl).set_active)(self.component, u8::from(on)) == K_RESULT_OK
        }
    }

    fn create_view(&self) -> Option<Vst3View> {
        if self.controller.is_null() {
            return None;
        }
        // SAFETY: `self.controller` is a live `IEditController`.
        let ptr = unsafe {
            let vtbl = *(self.controller as *const *const IEditControllerVtbl);
            ((*vtbl).create_view)(self.controller, c"editor".as_ptr())
        };
        (!ptr.is_null()).then_some(Vst3View { ptr })
    }

    fn run(
        &mut self,
        ins: &mut [AudioBusBuffers],
        outs: &mut [AudioBusBuffers],
        frames: usize,
    ) -> bool {
        let mut ctx = ProcessContext {
            state: K_PLAYING | K_TEMPO_VALID | K_TIME_SIG_VALID | K_CONT_TIME_VALID,
            sample_rate: self.rate,
            project_time_samples: self.project_samples,
            system_time: 0,
            continuous_time_samples: self.project_samples,
            project_time_music: 0.0,
            bar_position_music: 0.0,
            cycle_start_music: 0.0,
            cycle_end_music: 0.0,
            tempo: 120.0,
            time_sig_numerator: 4,
            time_sig_denominator: 4,
            chord: Chord {
                key_note: 0,
                root_note: 0,
                chord_mask: 0,
            },
            smpte_offset_subframes: 0,
            frame_rate: FrameRate {
                frames_per_second: 30,
                flags: 0,
            },
            samples_to_next_clock: 0,
        };
        self.out_changes.clear();
        let mut data = ProcessData {
            process_mode: K_REALTIME,
            symbolic_sample_size: K_SAMPLE32,
            num_samples: frames as i32,
            num_inputs: ins.len() as i32,
            num_outputs: outs.len() as i32,
            inputs: if ins.is_empty() {
                ptr::null_mut()
            } else {
                ins.as_mut_ptr()
            },
            outputs: if outs.is_empty() {
                ptr::null_mut()
            } else {
                outs.as_mut_ptr()
            },
            input_parameter_changes: self.param_changes.as_mut() as *mut ParamChanges
                as *mut c_void,
            output_parameter_changes: self.out_changes.as_mut() as *mut ParamChanges as *mut c_void,
            input_events: ptr::null_mut(),
            output_events: ptr::null_mut(),
            process_context: &mut ctx,
        };
        // SAFETY: all buffers and parameter change queues live for the `process` call.
        let ok = unsafe {
            let vtbl = *(self.processor as *const *const IAudioProcessorVtbl);
            ((*vtbl).process)(self.processor, &mut data) == K_RESULT_OK
        };
        self.param_changes.clear();
        ok
    }
}

impl Abi for Vst3Instance {
    fn ports(&mut self, _setup: &Setup, channels: usize) -> Result<Ports> {
        let taken = self.arrange(speaker_arrangement(channels as u16))
            || (channels == 1 && self.arrange(1 << 2));
        let [inputs, outputs] = [K_INPUT, K_OUTPUT].map(|direction| {
            let buses = self.arrangements(direction);
            for i in 0..buses.len() as i32 {
                // SAFETY: switching on the main bus of the inactive component, and the others off.
                unsafe {
                    let vtbl = *(self.component as *const *const IComponentVtbl);
                    let on = u8::from(i == 0);
                    ((*vtbl).activate_bus)(self.component, K_AUDIO, direction, i, on);
                }
            }
            (buses.into_iter().enumerate())
                .map(|(i, speakers)| match i {
                    0 if taken => channels,
                    _ => speakers.count_ones() as usize,
                })
                .collect()
        });
        Ok(Ports { inputs, outputs })
    }

    fn activate(&mut self, setup: &Setup) -> Result<()> {
        self.rate = setup.rate;
        let mut setup = ProcessSetup {
            process_mode: K_REALTIME,
            symbolic_sample_size: K_SAMPLE32,
            max_samples_per_block: setup.max_block as i32,
            sample_rate: setup.rate,
        };
        // SAFETY: configuring processing parameters of the inactive component.
        let ready = unsafe {
            let vtbl = *(self.processor as *const *const IAudioProcessorVtbl);
            ((*vtbl).setup_processing)(self.processor, &mut setup)
        };
        if ready != K_RESULT_OK {
            return Err(Error::Invalid("VST3 setupProcessing failed".into()));
        }
        if !self.set_active(true) {
            return Err(Error::Invalid("VST3 setActive failed".into()));
        }
        self.active = true;
        self.set_processing(true);
        Ok(())
    }

    fn deactivate(&mut self) {
        if std::mem::take(&mut self.active) {
            self.set_processing(false);
            self.set_active(false);
        }
    }

    fn clear(&mut self) {
        self.set_processing(false);
        self.set_active(false);
        self.set_active(true);
        self.set_processing(true);
        self.project_samples = 0;
    }

    fn latency(&self) -> u32 {
        // SAFETY: `self.processor` is a live `IAudioProcessor`.
        unsafe {
            let vtbl = *(self.processor as *const *const IAudioProcessorVtbl);
            ((*vtbl).get_latency_samples)(self.processor)
        }
    }

    fn params(&self) -> Vec<PluginParamInfo> {
        if self.controller.is_null() {
            return Vec::new();
        }
        // SAFETY: `self.controller` is a live `IEditController`.
        let vtbl = unsafe { *(self.controller as *const *const IEditControllerVtbl) };
        // SAFETY: querying parameter count.
        let count = unsafe { ((*vtbl).get_parameter_count)(self.controller) };
        let mut out = Vec::new();
        for i in 0..count.max(0) {
            // SAFETY: zero-initialized `ParameterInfo` filled by `getParameterInfo`.
            let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
            // SAFETY: querying parameter info at index `i`.
            if unsafe { ((*vtbl).get_parameter_info)(self.controller, i, &mut info) } != K_RESULT_OK
            {
                continue;
            }
            if info.flags & K_IS_HIDDEN != 0 {
                continue;
            }
            let mut param = PluginParamInfo {
                id: info.id,
                name: utf16_str(&info.title),
                units: utf16_str(&info.units),
                min: 0.0,
                max: 1.0,
                default: info.default_normalized_value.clamp(0.0, 1.0),
                step_count: info.step_count.max(0) as u32,
                read_only: info.flags & K_IS_READ_ONLY != 0,
                bypass: info.flags & K_IS_BYPASS != 0,
                display: String::new(),
            };
            param.display = self.text(&param, info.default_normalized_value);
            out.push(param);
        }
        out
    }

    fn value(&self, id: u32) -> Option<f64> {
        if self.controller.is_null() {
            return None;
        }
        // SAFETY: reading current normalized value from controller.
        let value = unsafe {
            let vtbl = *(self.controller as *const *const IEditControllerVtbl);
            ((*vtbl).get_param_normalized)(self.controller, id)
        };
        value.is_finite().then(|| value.clamp(0.0, 1.0))
    }

    fn text(&self, param: &PluginParamInfo, value: f64) -> String {
        if self.controller.is_null() {
            return format!("{value:.3}");
        }
        let mut text = [0u16; 128];
        // SAFETY: `self.controller` is a live `IEditController`.
        let ok = unsafe {
            let vtbl = *(self.controller as *const *const IEditControllerVtbl);
            ((*vtbl).get_param_string_by_value)(self.controller, param.id, value, &mut text)
        };
        if ok == K_RESULT_OK {
            let s = utf16_str(&text);
            if !s.is_empty() {
                return s;
            }
        }
        format!("{value:.3}")
    }

    fn write(&mut self, id: u32, value: f64) {
        let value = value.clamp(0.0, 1.0);
        if !self.controller.is_null() {
            // SAFETY: setting normalized parameter value on controller.
            unsafe {
                let vtbl = *(self.controller as *const *const IEditControllerVtbl);
                let _ = ((*vtbl).set_param_normalized)(self.controller, id, value);
            }
        }
        self.param_changes.push(id, value);
    }

    fn deliver(&mut self) {
        if self.active && !self.param_changes.queues.is_empty() {
            self.run(&mut [], &mut [], 0);
        }
    }

    fn state(&self) -> Vec<u8> {
        // SAFETY: `self.component` is a live `IComponent`.
        let comp_vtbl = unsafe { *(self.component as *const *const IComponentVtbl) };
        let comp_stream = MemoryStream::new(Vec::new());
        // SAFETY: writing component state into memory stream.
        let comp_bytes = unsafe {
            let ok = ((*comp_vtbl).get_state)(self.component, comp_stream as *mut c_void);
            let bytes = if ok == K_RESULT_OK {
                (*comp_stream).data.clone()
            } else {
                Vec::new()
            };
            com_release(comp_stream as *mut c_void);
            bytes
        };
        let ctrl_bytes = if !self.controller.is_null() && self.separate_controller {
            let ctrl_stream = MemoryStream::new(Vec::new());
            // SAFETY: writing separate controller state into memory stream.
            unsafe {
                let ctrl_vtbl = *(self.controller as *const *const IEditControllerVtbl);
                let ok = ((*ctrl_vtbl).get_state)(self.controller, ctrl_stream as *mut c_void);
                let bytes = if ok == K_RESULT_OK {
                    (*ctrl_stream).data.clone()
                } else {
                    Vec::new()
                };
                com_release(ctrl_stream as *mut c_void);
                bytes
            }
        } else {
            Vec::new()
        };
        if comp_bytes.is_empty() && ctrl_bytes.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(12 + comp_bytes.len() + ctrl_bytes.len());
        out.extend_from_slice(STATE_MAGIC);
        out.extend_from_slice(&(comp_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&comp_bytes);
        out.extend_from_slice(&(ctrl_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&ctrl_bytes);
        out
    }

    fn load(&mut self, bytes: &[u8]) {
        let (comp_bytes, ctrl_bytes) = if bytes.len() >= 12 && &bytes[..4] == STATE_MAGIC {
            let clen = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
            let comp_end = (8 + clen).min(bytes.len());
            let comp = &bytes[8..comp_end];
            let ctrl = if comp_end + 4 <= bytes.len() {
                let elen = u32::from_le_bytes([
                    bytes[comp_end],
                    bytes[comp_end + 1],
                    bytes[comp_end + 2],
                    bytes[comp_end + 3],
                ]) as usize;
                let end = (comp_end + 4 + elen).min(bytes.len());
                &bytes[comp_end + 4..end]
            } else {
                &[][..]
            };
            (comp, ctrl)
        } else {
            (bytes, &[][..])
        };
        // SAFETY: `self.component` is a live `IComponent`.
        let comp_vtbl = unsafe { *(self.component as *const *const IComponentVtbl) };
        if !comp_bytes.is_empty() {
            let stream = MemoryStream::new(comp_bytes.to_vec());
            // SAFETY: restoring component state and syncing to controller.
            unsafe {
                let _ = ((*comp_vtbl).set_state)(self.component, stream as *mut c_void);
                if !self.controller.is_null() {
                    (*stream).pos = 0;
                    let ctrl_vtbl = *(self.controller as *const *const IEditControllerVtbl);
                    let _ =
                        ((*ctrl_vtbl).set_component_state)(self.controller, stream as *mut c_void);
                }
                com_release(stream as *mut c_void);
            }
        }
        if !ctrl_bytes.is_empty() && !self.controller.is_null() && self.separate_controller {
            let stream = MemoryStream::new(ctrl_bytes.to_vec());
            // SAFETY: restoring separate controller state.
            unsafe {
                let ctrl_vtbl = *(self.controller as *const *const IEditControllerVtbl);
                let _ = ((*ctrl_vtbl).set_state)(self.controller, stream as *mut c_void);
                com_release(stream as *mut c_void);
            }
        }
    }

    fn process(&mut self, ins: &mut Planes, outs: &mut Planes, frames: usize) -> bool {
        let [mut ins, mut outs] = [ins, outs].map(|planes| {
            (planes.ports().into_iter())
                .map(|(channels, channel_buffers)| AudioBusBuffers {
                    num_channels: channels as i32,
                    silence_flags: 0,
                    channel_buffers,
                })
                .collect::<Vec<_>>()
        });
        let ok = self.run(&mut ins, &mut outs, frames);
        self.project_samples += frames as i64;
        ok
    }

    fn told(&mut self) -> Told {
        let told = self
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for &(id, value) in &told.edits {
            self.param_changes.push(id, value.clamp(0.0, 1.0));
        }
        told
    }

    fn has_editor(&self) -> bool {
        #[cfg(windows)]
        {
            self.create_view()
                .is_some_and(|v| v.is_platform_supported(c"HWND"))
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn open_editor(&self, title: &str) -> std::result::Result<NativeEditor, String> {
        let view = self
            .create_view()
            .ok_or_else(|| "plugin has no native editor view".to_string())?;
        NativeEditor::open_vst3(view, title)
    }
}

impl Drop for Vst3Instance {
    fn drop(&mut self) {
        self.deactivate();
        // SAFETY: disconnecting, terminating, and releasing all COM objects of the inactive plugin.
        unsafe {
            let comp_vtbl = *(self.component as *const *const IComponentVtbl);
            if self.connected {
                let a = *(self.comp_cp as *const *const IConnectionPointVtbl);
                let b = *(self.ctrl_cp as *const *const IConnectionPointVtbl);
                let _ = ((*a).disconnect)(self.comp_cp, self.ctrl_cp);
                let _ = ((*b).disconnect)(self.ctrl_cp, self.comp_cp);
            }
            com_release(self.comp_cp);
            com_release(self.ctrl_cp);
            if !self.controller.is_null() {
                let ctrl_vtbl = *(self.controller as *const *const IEditControllerVtbl);
                let _ = ((*ctrl_vtbl).set_component_handler)(self.controller, ptr::null_mut());
                if self.separate_controller {
                    let _ = ((*ctrl_vtbl).base.terminate)(self.controller);
                }
                com_release(self.controller);
            }
            let _ = ((*comp_vtbl).base.terminate)(self.component);
            com_release(self.processor);
            com_release(self.component);
            com_release(self.handler as *mut c_void);
            com_release(self.host_app as *mut c_void);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;
    use std::sync::{Arc, Mutex};

    use super::{
        ComponentHandler, K_LATENCY_CHANGED, K_PARAM_VALUES_CHANGED, Told, com_release,
        handler_restart_component,
    };

    #[test]
    fn restart_component_tells_what_changed() {
        let tell = |flags: i32| {
            let inbox = Arc::new(Mutex::new(Told::default()));
            let handler = ComponentHandler::new(Arc::clone(&inbox));
            // SAFETY: invoking our own COM `IComponentHandler::restartComponent` on a live handler.
            unsafe {
                handler_restart_component(handler as *mut c_void, flags);
                com_release(handler as *mut c_void);
            }
            let told = std::mem::take(&mut *inbox.lock().unwrap());
            (told.restart, told.params, told.values)
        };
        assert_eq!(tell(K_LATENCY_CHANGED), (true, false, false));
        assert_eq!(tell(K_PARAM_VALUES_CHANGED), (false, false, true));
    }
}
