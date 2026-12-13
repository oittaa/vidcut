use std::os::raw::{c_int, c_void};
use std::ptr;

use vidcut_project::model::{DolbyVision, Hdr, MasteringDisplay};

use crate::error::{Error, Result};
use crate::ffmpeg::{self, codec, ffi, format, frame};
use crate::light::FrameLight;

use ffi::AVFrameSideDataType as Sd;

const M1: f64 = 2610.0 / 16384.0;
const M2: f64 = 2523.0 / 4096.0 * 128.0;
const C1: f64 = 3424.0 / 4096.0;
const C2: f64 = 2413.0 / 4096.0 * 32.0;
const C3: f64 = 2392.0 / 4096.0 * 32.0;

const LMS_TO_BT2020: [f64; 9] = [
    3.064_396_767_855_625,
    -2.165_961_226_711_146,
    0.101_564_458_855_521,
    -0.656_131_305_402_615_5,
    1.785_569_412_983_412,
    -0.129_438_107_580_796_6,
    0.017_360_633_500_538_5,
    -0.047_244_531_564_539_9,
    1.029_883_898_064_001_4,
];

const AV_DOVI_MAPPING_POLYNOMIAL: c_int = 0;
const AV_DOVI_MAPPING_MMR: c_int = 1;
const AV_DOVI_NLQ_NONE: c_int = -1;
const AV_DOVI_MAX_PIECES: usize = 8;
const COEF_LOG2_DENOM: u8 = 23;
const DOVI_T35_PREFIX: [u8; 7] = [0xB5, 0x00, 0x3B, 0x00, 0x00, 0x08, 0x00];
const EMDF_HEADER: u32 = 0x01BE_6841;

const YCC_TO_RGB: [c_int; 9] = [9574, 0, 13802, 9574, -1540, -5348, 9574, 17610, 0];
const YCC_TO_RGB_OFFSET: [c_int; 3] = [1, 8, 8];
const RGB_TO_LMS: [c_int; 9] = [7222, 8771, 390, 2654, 12430, 1300, 0, 422, 15962];

const HLG_TO_PQ_PIVOTS: [u16; AV_DOVI_MAX_PIECES + 1] = [64, 76, 100, 160, 240, 355, 512, 720, 940];
const HLG_TO_PQ_LUMA: [[i64; 3]; AV_DOVI_MAX_PIECES] = [
    [1_408_319, -36_545_562, 358_289_201],
    [-645_474, 19_958_131, -30_162_293],
    [-645_871, 20_291_097, -33_526_954],
    [-253_159, 15_255_060, -17_381_857],
    [211_855, 11_285_301, -8_909_561],
    [733_113, 8_273_891, -4_560_207],
    [2_623_211, 447_282, 3_532_091],
    [1_600_988, 3_353_062, 1_467_093],
];
const HLG_TO_PQ_CHROMA: [(i64, [[i64; 7]; 3]); 2] = [
    (
        -3_135_796,
        [
            [
                10_949_759,
                22_369_004,
                -884_649,
                -21_877_566,
                4_071_375,
                2_398_889,
                -8_135_928,
            ],
            [
                -7_531_141,
                -20_122_125,
                158_244,
                32_711_328,
                -6_427_761,
                -3_561_343,
                15_099_213,
            ],
            [
                1_804_085,
                8_891_301,
                312_568,
                -19_138_011,
                4_456_556,
                2_981_110,
                2_321_345,
            ],
        ],
    ),
    (
        -5_458_929,
        [
            [
                17_168_848,
                -4_506_686,
                33_542_407,
                11_084_067,
                -35_788_673,
                9_491_709,
                -19_180_365,
            ],
            [
                -14_636_347,
                866_838,
                -37_943_252,
                -10_289_914,
                63_308_601,
                -7_041_580,
                21_607_372,
            ],
            [
                4_451_574,
                457_133,
                18_937_083,
                5_246_177,
                -40_927_900,
                2_626_156,
                1_382_831,
            ],
        ],
    ),
];

#[repr(C)]
struct AvDoviConfig {
    dv_version_major: u8,
    dv_version_minor: u8,
    dv_profile: u8,
    dv_level: u8,
    rpu_present_flag: u8,
    el_present_flag: u8,
    bl_present_flag: u8,
    dv_bl_signal_compatibility_id: u8,
    dv_md_compression: u8,
}

#[repr(C)]
struct AvDoviRpuDataHeader {
    rpu_type: u8,
    rpu_format: u16,
    vdr_rpu_profile: u8,
    vdr_rpu_level: u8,
    chroma_resampling_explicit_filter_flag: u8,
    coef_data_type: u8,
    coef_log2_denom: u8,
    vdr_rpu_normalized_idc: u8,
    bl_video_full_range_flag: u8,
    bl_bit_depth: u8,
    el_bit_depth: u8,
    vdr_bit_depth: u8,
    spatial_resampling_filter_flag: u8,
    el_spatial_resampling_filter_flag: u8,
    disable_residual_flag: u8,
    ext_mapping_idc_0_4: u8,
    ext_mapping_idc_5_7: u8,
}

#[repr(C)]
struct AvDoviReshapingCurve {
    num_pivots: u8,
    pivots: [u16; AV_DOVI_MAX_PIECES + 1],
    mapping_idc: [c_int; AV_DOVI_MAX_PIECES],
    poly_order: [u8; AV_DOVI_MAX_PIECES],
    poly_coef: [[i64; 3]; AV_DOVI_MAX_PIECES],
    mmr_order: [u8; AV_DOVI_MAX_PIECES],
    mmr_constant: [i64; AV_DOVI_MAX_PIECES],
    mmr_coef: [[[i64; 7]; 3]; AV_DOVI_MAX_PIECES],
}

#[repr(C)]
struct AvDoviNlqParams {
    nlq_offset: u16,
    vdr_in_max: u64,
    linear_deadzone_slope: u64,
    linear_deadzone_threshold: u64,
}

#[repr(C)]
struct AvDoviDataMapping {
    vdr_rpu_id: u8,
    mapping_color_space: u8,
    mapping_chroma_format_idc: u8,
    curves: [AvDoviReshapingCurve; 3],
    nlq_method_idc: c_int,
    num_x_partitions: u32,
    num_y_partitions: u32,
    nlq: [AvDoviNlqParams; 3],
    nlq_pivots: [u16; 2],
}

#[repr(C)]
struct AvDoviColorMetadata {
    dm_metadata_id: u8,
    scene_refresh_flag: u8,
    ycc_to_rgb_matrix: [ffi::AVRational; 9],
    ycc_to_rgb_offset: [ffi::AVRational; 3],
    rgb_to_lms_matrix: [ffi::AVRational; 9],
    signal_eotf: u16,
    signal_eotf_param0: u16,
    signal_eotf_param1: u16,
    signal_eotf_param2: u32,
    signal_bit_depth: u8,
    signal_color_space: u8,
    signal_chroma_format: u8,
    signal_full_range_flag: u8,
    source_min_pq: u16,
    source_max_pq: u16,
    source_diagonal: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvCiexy {
    x: ffi::AVRational,
    y: ffi::AVRational,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvColorPrimariesDesc {
    wp: AvCiexy,
    r: AvCiexy,
    g: AvCiexy,
    b: AvCiexy,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel1 {
    min_pq: u16,
    max_pq: u16,
    avg_pq: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel2 {
    target_max_pq: u16,
    trim_slope: u16,
    trim_offset: u16,
    trim_power: u16,
    trim_chroma_weight: u16,
    trim_saturation_gain: u16,
    ms_weight: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel3 {
    min_pq_offset: u16,
    max_pq_offset: u16,
    avg_pq_offset: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel4 {
    anchor_pq: u16,
    anchor_power: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel5 {
    left_offset: u16,
    right_offset: u16,
    top_offset: u16,
    bottom_offset: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel6 {
    max_luminance: u16,
    min_luminance: u16,
    max_cll: u16,
    max_fall: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel8 {
    target_display_index: u8,
    trim_slope: u16,
    trim_offset: u16,
    trim_power: u16,
    trim_chroma_weight: u16,
    trim_saturation_gain: u16,
    ms_weight: u16,
    target_mid_contrast: u16,
    clip_trim: u16,
    saturation_vector_field: [u8; 6],
    hue_vector_field: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel9 {
    source_primary_index: u8,
    source_display_primaries: AvColorPrimariesDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel10 {
    target_display_index: u8,
    target_max_pq: u16,
    target_min_pq: u16,
    target_primary_index: u8,
    target_display_primaries: AvColorPrimariesDesc,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel11 {
    content_type: u8,
    whitepoint: u8,
    reference_mode_flag: u8,
    sharpness: u8,
    noise_reduction: u8,
    mpeg_noise_reduction: u8,
    frame_rate_conversion: u8,
    brightness: u8,
    color: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel254 {
    dm_mode: u8,
    dm_version_index: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AvDoviDmLevel255 {
    dm_run_mode: u8,
    dm_run_version: u8,
    dm_debug: [u8; 4],
}

#[repr(C)]
union AvDoviDmUnion {
    l1: AvDoviDmLevel1,
    l2: AvDoviDmLevel2,
    l3: AvDoviDmLevel3,
    l4: AvDoviDmLevel4,
    l5: AvDoviDmLevel5,
    l6: AvDoviDmLevel6,
    l8: AvDoviDmLevel8,
    l9: AvDoviDmLevel9,
    l10: AvDoviDmLevel10,
    l11: AvDoviDmLevel11,
    l254: AvDoviDmLevel254,
    l255: AvDoviDmLevel255,
}

#[repr(C)]
struct AvDoviDmData {
    level: u8,
    u: AvDoviDmUnion,
}

#[repr(C)]
struct AvDoviMetadata {
    header_offset: usize,
    mapping_offset: usize,
    color_offset: usize,
    ext_block_offset: usize,
    ext_block_size: usize,
    num_ext_blocks: c_int,
}

unsafe extern "C" {
    fn av_dovi_metadata_alloc(size: *mut usize) -> *mut AvDoviMetadata;
    fn av_dovi_alloc(size: *mut usize) -> *mut AvDoviConfig;
}

unsafe fn dovi_header(m: *const AvDoviMetadata) -> *const AvDoviRpuDataHeader {
    // SAFETY: offset comes from FFmpeg's AVDOVIMetadata layout.
    unsafe { m.cast::<u8>().add((*m).header_offset).cast() }
}

unsafe fn dovi_header_mut(m: *mut AvDoviMetadata) -> *mut AvDoviRpuDataHeader {
    // SAFETY: offset comes from FFmpeg's AVDOVIMetadata layout.
    unsafe { m.cast::<u8>().add((*m).header_offset).cast() }
}

unsafe fn dovi_mapping(m: *const AvDoviMetadata) -> *const AvDoviDataMapping {
    // SAFETY: offset comes from FFmpeg's AVDOVIMetadata layout.
    unsafe { m.cast::<u8>().add((*m).mapping_offset).cast() }
}

unsafe fn dovi_mapping_mut(m: *mut AvDoviMetadata) -> *mut AvDoviDataMapping {
    // SAFETY: offset comes from FFmpeg's AVDOVIMetadata layout.
    unsafe { m.cast::<u8>().add((*m).mapping_offset).cast() }
}

unsafe fn dovi_color(m: *const AvDoviMetadata) -> *const AvDoviColorMetadata {
    // SAFETY: offset comes from FFmpeg's AVDOVIMetadata layout.
    unsafe { m.cast::<u8>().add((*m).color_offset).cast() }
}

unsafe fn dovi_color_mut(m: *mut AvDoviMetadata) -> *mut AvDoviColorMetadata {
    // SAFETY: offset comes from FFmpeg's AVDOVIMetadata layout.
    unsafe { m.cast::<u8>().add((*m).color_offset).cast() }
}

unsafe fn dovi_ext(m: *const AvDoviMetadata, idx: usize) -> *const AvDoviDmData {
    // SAFETY: offset and stride come from FFmpeg's AVDOVIMetadata layout.
    unsafe {
        m.cast::<u8>()
            .add((*m).ext_block_offset + (*m).ext_block_size * idx)
            .cast()
    }
}

unsafe fn dovi_ext_mut(m: *mut AvDoviMetadata, idx: usize) -> *mut AvDoviDmData {
    // SAFETY: offset and stride come from FFmpeg's AVDOVIMetadata layout.
    unsafe {
        m.cast::<u8>()
            .add((*m).ext_block_offset + (*m).ext_block_size * idx)
            .cast()
    }
}

fn q2f(q: ffi::AVRational) -> f64 {
    if q.den == 0 {
        0.0
    } else {
        f64::from(q.num) / f64::from(q.den)
    }
}

fn pq_eotf(v: f64) -> f64 {
    if v <= 0.0 {
        return 0.0;
    }
    let p = v.powf(1.0 / M2);
    let num = (p - C1).max(0.0);
    let den = C2 - C3 * p;
    if den <= 0.0 {
        1.0
    } else {
        (num / den).powf(1.0 / M1)
    }
}

pub(crate) fn pq_oetf(l: f64) -> f64 {
    if l <= 0.0 {
        return 0.0;
    }
    let p = l.powf(M1);
    ((C1 + C2 * p) / (1.0 + C3 * p)).powf(M2)
}

fn nits_to_pq12(nits: f64) -> u16 {
    pq12(pq_oetf((nits / 10_000.0).clamp(0.0, 1.0)))
}

fn pq12(pq: f64) -> u16 {
    (pq * 4095.0).round().clamp(0.0, 4095.0) as u16
}

fn dv_level(width: u32, height: u32, fps: f64) -> u8 {
    let side = width.max(height);
    let pps = (f64::from(width) * f64::from(height) * fps.max(1.0)).round() as u64;
    let table: [(u8, u32, u64); 12] = [
        (1, 1280, 1280 * 720 * 24),
        (2, 1280, 1280 * 720 * 30),
        (3, 1920, 1920 * 1080 * 24),
        (4, 1920, 1920 * 1080 * 30),
        (5, 1920, 1920 * 1080 * 60),
        (6, 3840, 3840 * 2160 * 24),
        (7, 3840, 3840 * 2160 * 30),
        (8, 3840, 3840 * 2160 * 48),
        (9, 3840, 3840 * 2160 * 60),
        (10, 3840, 3840 * 2160 * 120),
        (11, 7680, 7680 * 4320 * 30),
        (12, 7680, 7680 * 4320 * 60),
    ];
    for (level, max_side, max_pps) in table {
        if side <= max_side && pps <= max_pps {
            return level;
        }
    }
    13
}

pub fn has_dolby_vision(f: &frame::Video) -> bool {
    // SAFETY: reading side data pointer on a valid AVFrame.
    unsafe { !ffi::av_frame_get_side_data(f.as_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA).is_null() }
}

/// # Safety
/// `stream` is a valid output stream whose codecpar has been initialized before `write_header`.
pub unsafe fn attach_stream_config(
    stream: *mut ffi::AVStream,
    id: codec::Id,
    hdr: Hdr,
    size: (u32, u32),
    fps: f64,
) -> Result<()> {
    let av1 = match id {
        codec::Id::HEVC => false,
        codec::Id::AV1 => true,
        _ => return Ok(()),
    };
    let dv = DolbyVision::of_output(av1, hdr);
    // SAFETY: caller guarantees `stream` and its `codecpar` are valid before `write_header`.
    unsafe {
        let par = (*stream).codecpar;
        if par.is_null() {
            return Ok(());
        }
        let existing = ffi::av_packet_side_data_get(
            (*par).coded_side_data,
            (*par).nb_coded_side_data,
            ffi::AVPacketSideDataType::AV_PKT_DATA_DOVI_CONF,
        );
        if !existing.is_null() {
            return Ok(());
        }
        let mut cfg_size = 0usize;
        let cfg = av_dovi_alloc(&mut cfg_size);
        if cfg.is_null() {
            return Err(Error::Invalid(
                "out of memory for Dolby Vision configuration".into(),
            ));
        }
        (*cfg).dv_version_major = 1;
        (*cfg).dv_version_minor = 0;
        (*cfg).dv_profile = dv.profile;
        (*cfg).dv_level = dv_level(size.0, size.1, fps);
        (*cfg).rpu_present_flag = 1;
        (*cfg).el_present_flag = 0;
        (*cfg).bl_present_flag = 1;
        (*cfg).dv_bl_signal_compatibility_id = dv.compatibility;
        if cfg_size >= std::mem::size_of::<AvDoviConfig>() {
            (*cfg).dv_md_compression = 0;
        }
        let added = ffi::av_packet_side_data_add(
            &mut (*par).coded_side_data,
            &mut (*par).nb_coded_side_data,
            ffi::AVPacketSideDataType::AV_PKT_DATA_DOVI_CONF,
            cfg.cast::<c_void>(),
            cfg_size,
            0,
        );
        if added.is_null() {
            ffi::av_free(cfg.cast());
            return Err(Error::Invalid(
                "out of memory for Dolby Vision configuration".into(),
            ));
        }
    }
    Ok(())
}

fn output_metadata(hdr: Hdr) -> Result<(*mut AvDoviMetadata, usize)> {
    let mut size = 0usize;
    // SAFETY: fills a fresh AVDOVIMetadata through the offsets that FFmpeg set in it.
    unsafe {
        let meta = av_dovi_metadata_alloc(&mut size);
        if meta.is_null() {
            return Err(Error::Invalid(
                "out of memory for Dolby Vision metadata".into(),
            ));
        }
        describe_output(
            &mut *dovi_header_mut(meta),
            &mut *dovi_mapping_mut(meta),
            &mut *dovi_color_mut(meta),
            hdr,
        );
        Ok((meta, size))
    }
}

fn describe_output(
    header: &mut AvDoviRpuDataHeader,
    mapping: &mut AvDoviDataMapping,
    color: &mut AvDoviColorMetadata,
    hdr: Hdr,
) {
    header.rpu_type = 2;
    header.rpu_format = 18;
    header.vdr_rpu_profile = 1;
    header.vdr_rpu_level = 0;
    header.chroma_resampling_explicit_filter_flag = 0;
    header.coef_data_type = 0;
    header.coef_log2_denom = COEF_LOG2_DENOM;
    header.vdr_rpu_normalized_idc = 1;
    header.bl_video_full_range_flag = 0;
    header.bl_bit_depth = 10;
    header.el_bit_depth = 10;
    header.vdr_bit_depth = 12;
    header.spatial_resampling_filter_flag = 0;
    header.el_spatial_resampling_filter_flag = 0;
    header.disable_residual_flag = 1;
    header.ext_mapping_idc_0_4 = 0;
    header.ext_mapping_idc_5_7 = 0;

    mapping.vdr_rpu_id = 0;
    mapping.mapping_color_space = 0;
    mapping.mapping_chroma_format_idc = 0;
    for curve in &mut mapping.curves {
        curve.num_pivots = 2;
        curve.pivots = [0; AV_DOVI_MAX_PIECES + 1];
        curve.pivots[1] = 1023;
        curve.mapping_idc = [AV_DOVI_MAPPING_POLYNOMIAL; AV_DOVI_MAX_PIECES];
        curve.poly_order = [0; AV_DOVI_MAX_PIECES];
        curve.poly_order[0] = 1;
        curve.poly_coef = [[0; 3]; AV_DOVI_MAX_PIECES];
        curve.poly_coef[0][1] = 1i64 << COEF_LOG2_DENOM;
    }
    if hdr == Hdr::Hlg {
        let [luma, chroma @ ..] = &mut mapping.curves;
        luma.num_pivots = HLG_TO_PQ_PIVOTS.len() as u8;
        luma.pivots = HLG_TO_PQ_PIVOTS;
        luma.poly_order = [2; AV_DOVI_MAX_PIECES];
        luma.poly_coef = HLG_TO_PQ_LUMA;
        for (curve, (constant, coef)) in chroma.iter_mut().zip(HLG_TO_PQ_CHROMA) {
            curve.mapping_idc[0] = AV_DOVI_MAPPING_MMR;
            curve.mmr_order[0] = coef.len() as u8;
            curve.mmr_constant[0] = constant;
            curve.mmr_coef[0] = coef;
        }
    }
    mapping.nlq_method_idc = AV_DOVI_NLQ_NONE;
    mapping.num_x_partitions = 1;
    mapping.num_y_partitions = 1;

    color.dm_metadata_id = 0;
    color.scene_refresh_flag = 0;
    color.ycc_to_rgb_matrix = YCC_TO_RGB.map(|num| ffi::AVRational { num, den: 1 << 13 });
    color.ycc_to_rgb_offset = YCC_TO_RGB_OFFSET.map(|num| ffi::AVRational { num, den: 16 });
    color.rgb_to_lms_matrix = RGB_TO_LMS.map(|num| ffi::AVRational { num, den: 1 << 14 });
    color.signal_eotf = 65535;
    color.signal_eotf_param0 = 0;
    color.signal_eotf_param1 = 0;
    color.signal_eotf_param2 = 0;
    color.signal_bit_depth = 12;
    color.signal_color_space = 0;
    color.signal_chroma_format = 0;
    color.signal_full_range_flag = 1;
    color.source_min_pq = 7;
    color.source_max_pq = nits_to_pq12(1000.0);
    color.source_diagonal = 42;
}

unsafe fn attach_dovi_metadata(
    f: &mut frame::Video,
    meta: *mut AvDoviMetadata,
    size: usize,
) -> Result<()> {
    // SAFETY: transfers ownership of FFmpeg-allocated `meta` into `AVBufferRef` on `f`.
    unsafe {
        let mut buf = ffi::av_buffer_create(
            meta.cast::<u8>(),
            size,
            Some(ffi::av_buffer_default_free),
            ptr::null_mut(),
            0,
        );
        if buf.is_null() {
            ffi::av_free(meta.cast());
            return Err(Error::Invalid(
                "out of memory for Dolby Vision metadata".into(),
            ));
        }
        ffi::av_frame_remove_side_data(f.as_mut_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA);
        ffi::av_frame_remove_side_data(f.as_mut_ptr(), Sd::AV_FRAME_DATA_DOVI_RPU_BUFFER);
        if ffi::av_frame_new_side_data_from_buf(
            f.as_mut_ptr(),
            Sd::AV_FRAME_DATA_DOVI_METADATA,
            buf,
        )
        .is_null()
        {
            ffi::av_buffer_unref(&mut buf);
            return Err(Error::Invalid(
                "out of memory for Dolby Vision metadata".into(),
            ));
        }
    }
    Ok(())
}

pub fn synthesize(
    f: &mut frame::Video,
    light: FrameLight,
    hdr: Hdr,
    mastering: Option<MasteringDisplay>,
) -> Result<()> {
    let (meta, size) = output_metadata(hdr)?;
    // SAFETY: fills FFmpeg's AVDOVIMetadata before attaching it to `f`.
    unsafe {
        if let Some(m) = mastering {
            let color = &mut *dovi_color_mut(meta);
            color.source_min_pq = nits_to_pq12(m.min_nits);
            color.source_max_pq = nits_to_pq12(m.max_nits);
        }
        let min_pq = nits_to_pq12(f64::from(light.min));
        let max_pq = nits_to_pq12(f64::from(light.max)).max(min_pq);
        let avg_pq = pq12(f64::from(light.average_pq)).clamp(min_pq, max_pq);
        let ext = &mut *dovi_ext_mut(meta, 0);
        ext.level = 1;
        ext.u.l1 = AvDoviDmLevel1 {
            min_pq,
            max_pq,
            avg_pq,
        };
        (*meta).num_ext_blocks = 1;
        attach_dovi_metadata(f, meta, size)
    }
}

pub fn carry(f: &mut frame::Video, hdr: Hdr) -> Result<bool> {
    // SAFETY: reads the AVDOVIMetadata of `f` and copies its light and display data into a fresh one of the same layout.
    unsafe {
        let sd = ffi::av_frame_get_side_data(f.as_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA);
        if sd.is_null() || (*sd).size < std::mem::size_of::<AvDoviMetadata>() {
            return Ok(false);
        }
        let from = (*sd).data as *const AvDoviMetadata;
        let (meta, size) = output_metadata(hdr)?;
        let source = &*dovi_color(from);
        let color = &mut *dovi_color_mut(meta);
        color.dm_metadata_id = source.dm_metadata_id;
        color.scene_refresh_flag = source.scene_refresh_flag;
        if source.source_max_pq > 0 {
            color.source_min_pq = source.source_min_pq;
            color.source_max_pq = source.source_max_pq;
        }
        if source.source_diagonal > 0 {
            color.source_diagonal = source.source_diagonal;
        }
        ptr::copy_nonoverlapping(
            dovi_ext(from, 0).cast::<u8>(),
            dovi_ext_mut(meta, 0).cast::<u8>(),
            (*from).num_ext_blocks.max(0) as usize * (*from).ext_block_size,
        );
        (*meta).num_ext_blocks = (*from).num_ext_blocks;
        attach_dovi_metadata(f, meta, size)?;
    }
    Ok(true)
}

fn eval_curve_poly(curve: &AvDoviReshapingCurve, scale: f64, coef_scale: f64, x: f64) -> f64 {
    let pieces = usize::from(curve.num_pivots)
        .saturating_sub(1)
        .min(AV_DOVI_MAX_PIECES);
    if pieces == 0 {
        return x.clamp(0.0, 1.0);
    }
    let mut p = pieces - 1;
    for i in 0..pieces {
        if x < f64::from(curve.pivots[i + 1]) * scale {
            p = i;
            break;
        }
    }
    let order = curve.poly_order[p].min(2);
    let c = &curve.poly_coef[p];
    let mut v = c[0] as f64 * coef_scale + (c[1] as f64 * coef_scale) * x;
    if order >= 2 {
        v += (c[2] as f64 * coef_scale) * x * x;
    }
    v.clamp(0.0, 1.0)
}

fn eval_curve_mmr(
    curve: &AvDoviReshapingCurve,
    scale: f64,
    coef_scale: f64,
    comp: usize,
    ipt: [f64; 3],
) -> f64 {
    let pieces = usize::from(curve.num_pivots)
        .saturating_sub(1)
        .min(AV_DOVI_MAX_PIECES);
    if pieces == 0 {
        return ipt[comp].clamp(0.0, 1.0);
    }
    let mut p = pieces - 1;
    for i in 0..pieces {
        if ipt[comp] < f64::from(curve.pivots[i + 1]) * scale {
            p = i;
            break;
        }
    }
    if curve.mapping_idc[p] != AV_DOVI_MAPPING_MMR {
        return eval_curve_poly(curve, scale, coef_scale, ipt[comp]);
    }
    let order = usize::from(curve.mmr_order[p].clamp(1, 3));
    let [x, y, z] = ipt;
    let terms = [x, y, z, x * y, x * z, y * z, x * y * z];
    let mut pows = terms;
    let mut v = curve.mmr_constant[p] as f64 * coef_scale;
    for (o, coef) in curve.mmr_coef[p].iter().enumerate().take(order) {
        for j in 0..7 {
            v += (coef[j] as f64 * coef_scale) * pows[j];
        }
        if o + 1 < order {
            for j in 0..7 {
                pows[j] *= terms[j];
            }
        }
    }
    v.clamp(0.0, 1.0)
}

struct YuvNorm {
    y: Vec<f32>,
    u: Vec<f32>,
    v: Vec<f32>,
    w: usize,
    h: usize,
}

fn sample_yuv_norm(f: &frame::Video) -> Option<YuvNorm> {
    use ffi::AVPixelFormat as F;
    let (w, h) = (f.width() as usize, f.height() as usize);
    if w == 0 || h == 0 {
        return None;
    }
    let (semi, shift, wide, x_sub, y_sub, fmt_bits) = match ffi::AVPixelFormat::from(f.format()) {
        F::AV_PIX_FMT_NV12 => (true, 0u32, false, 2usize, 2usize, 8u32),
        F::AV_PIX_FMT_NV16 => (true, 0, false, 2, 1, 8),
        F::AV_PIX_FMT_NV24 => (true, 0, false, 1, 1, 8),
        F::AV_PIX_FMT_P010LE => (true, 6, true, 2, 2, 10),
        F::AV_PIX_FMT_P210LE => (true, 6, true, 2, 1, 10),
        F::AV_PIX_FMT_P410LE => (true, 6, true, 1, 1, 10),
        F::AV_PIX_FMT_P012LE => (true, 4, true, 2, 2, 12),
        F::AV_PIX_FMT_P212LE => (true, 4, true, 2, 1, 12),
        F::AV_PIX_FMT_P412LE => (true, 4, true, 1, 1, 12),
        F::AV_PIX_FMT_P016LE => (true, 0, true, 2, 2, 16),
        F::AV_PIX_FMT_P216LE => (true, 0, true, 2, 1, 16),
        F::AV_PIX_FMT_P416LE => (true, 0, true, 1, 1, 16),
        F::AV_PIX_FMT_YUV420P | F::AV_PIX_FMT_YUVJ420P => (false, 0, false, 2, 2, 8),
        F::AV_PIX_FMT_YUV422P | F::AV_PIX_FMT_YUVJ422P => (false, 0, false, 2, 1, 8),
        F::AV_PIX_FMT_YUV444P | F::AV_PIX_FMT_YUVJ444P => (false, 0, false, 1, 1, 8),
        F::AV_PIX_FMT_YUV420P10LE => (false, 0, true, 2, 2, 10),
        F::AV_PIX_FMT_YUV422P10LE => (false, 0, true, 2, 1, 10),
        F::AV_PIX_FMT_YUV444P10LE => (false, 0, true, 1, 1, 10),
        F::AV_PIX_FMT_YUV420P12LE => (false, 0, true, 2, 2, 12),
        F::AV_PIX_FMT_YUV422P12LE => (false, 0, true, 2, 1, 12),
        F::AV_PIX_FMT_YUV444P12LE => (false, 0, true, 1, 1, 12),
        F::AV_PIX_FMT_YUV420P16LE => (false, 0, true, 2, 2, 16),
        F::AV_PIX_FMT_YUV422P16LE => (false, 0, true, 2, 1, 16),
        F::AV_PIX_FMT_YUV444P16LE => (false, 0, true, 1, 1, 16),
        _ => return None,
    };
    let max_code = f64::from((1u32 << fmt_bits) - 1);
    let read_plane = |plane: usize, x: usize, y: usize| -> f32 {
        let data = f.data(plane);
        let stride = f.stride(plane);
        let v = if wide {
            let at = y * stride + 2 * x;
            u16::from_le_bytes([data[at], data[at + 1]]) >> shift
        } else {
            u16::from(data[y * stride + x])
        };
        (f64::from(v) / max_code).clamp(0.0, 1.0) as f32
    };
    let read_uv = |cx: usize, cy: usize| -> (f32, f32) {
        if semi {
            let data = f.data(1);
            let stride = f.stride(1);
            if wide {
                let at = cy * stride + 4 * cx;
                let u = u16::from_le_bytes([data[at], data[at + 1]]) >> shift;
                let v = u16::from_le_bytes([data[at + 2], data[at + 3]]) >> shift;
                (
                    (f64::from(u) / max_code).clamp(0.0, 1.0) as f32,
                    (f64::from(v) / max_code).clamp(0.0, 1.0) as f32,
                )
            } else {
                let at = cy * stride + 2 * cx;
                (
                    (f64::from(data[at]) / max_code).clamp(0.0, 1.0) as f32,
                    (f64::from(data[at + 1]) / max_code).clamp(0.0, 1.0) as f32,
                )
            }
        } else {
            (read_plane(1, cx, cy), read_plane(2, cx, cy))
        }
    };
    let cw = w.div_ceil(x_sub);
    let ch = h.div_ceil(y_sub);
    let mut y_out = Vec::with_capacity(w * h);
    let mut u_out = Vec::with_capacity(w * h);
    let mut v_out = Vec::with_capacity(w * h);
    let [site_x, site_y] = crate::screen::chroma_site(f, (x_sub as u32, y_sub as u32));
    let between = |at: usize, sub: usize, site: f64, count: usize| {
        let last = count - 1;
        let c = ((at as f64 + 0.5) / sub as f64 + site - 0.5).clamp(0.0, last as f64);
        let first = c as usize;
        (first, (first + 1).min(last), c.fract() as f32)
    };
    let columns: Vec<_> = (0..w).map(|x| between(x, x_sub, site_x, cw)).collect();
    for y in 0..h {
        let (cy0, cy1, fy) = between(y, y_sub, site_y, ch);
        for (x, &(cx0, cx1, fx)) in columns.iter().enumerate() {
            y_out.push(read_plane(0, x, y));
            let (u00, v00) = read_uv(cx0, cy0);
            let (u10, v10) = read_uv(cx1, cy0);
            let (u01, v01) = read_uv(cx0, cy1);
            let (u11, v11) = read_uv(cx1, cy1);
            let u0 = u00 + (u10 - u00) * fx;
            let u1 = u01 + (u11 - u01) * fx;
            let v0 = v00 + (v10 - v00) * fx;
            let v1 = v01 + (v11 - v01) * fx;
            u_out.push(u0 + (u1 - u0) * fy);
            v_out.push(v0 + (v1 - v0) * fy);
        }
    }
    Some(YuvNorm {
        y: y_out,
        u: u_out,
        v: v_out,
        w,
        h,
    })
}

fn reshaped(
    src: &frame::Video,
    header: &AvDoviRpuDataHeader,
    mapping: &AvDoviDataMapping,
    color: &AvDoviColorMetadata,
) -> Result<frame::Video> {
    let cpu = if crate::hw::on_gpu(src) {
        let mut dst = frame::Video::empty();
        // SAFETY: transfers hardware frame to CPU memory into a fresh AVFrame.
        let r = unsafe { ffi::av_hwframe_transfer_data(dst.as_mut_ptr(), src.as_ptr(), 0) };
        if r < 0 {
            return Err(Error::Ffmpeg {
                context: "copying Dolby Vision picture from GPU".into(),
                source: ffmpeg::Error::from(r),
            });
        }
        // SAFETY: copies timestamps and side data from `src` onto `dst`.
        unsafe { ffi::av_frame_copy_props(dst.as_mut_ptr(), src.as_ptr()) };
        dst
    } else {
        src.clone()
    };
    let bits = u32::from(header.bl_bit_depth.clamp(8, 12));
    let Some(YuvNorm {
        y: ip,
        u: pp,
        v: tp,
        w,
        h,
    }) = sample_yuv_norm(&cpu)
    else {
        return Err(Error::Invalid(format!(
            "unsupported pixel format {:?} for Dolby Vision reshaping",
            cpu.format()
        )));
    };
    let pivot_scale = 1.0 / f64::from((1u32 << bits) - 1);
    let coef_scale = 1.0 / (1u64 << header.coef_log2_denom.min(32)) as f64;
    let y2r: [f64; 9] = color.ycc_to_rgb_matrix.map(q2f);
    let off: [f64; 3] = color.ycc_to_rgb_offset.map(q2f);
    let r2l: [f64; 9] = color.rgb_to_lms_matrix.map(q2f);
    let mut out = frame::Video::new(format::Pixel::GBRPF32LE, w as u32, h as u32);
    // SAFETY: copies timing and side data from `cpu` then sets BT.2020 PQ RGB tags.
    unsafe {
        ffi::av_frame_copy_props(out.as_mut_ptr(), cpu.as_ptr());
        let raw = out.as_mut_ptr();
        (*raw).color_primaries = ffi::AVColorPrimaries::AVCOL_PRI_BT2020;
        (*raw).color_trc = ffi::AVColorTransferCharacteristic::AVCOL_TRC_SMPTE2084;
        (*raw).colorspace = ffi::AVColorSpace::AVCOL_SPC_BT2020_NCL;
        (*raw).color_range = ffi::AVColorRange::AVCOL_RANGE_JPEG;
    }
    let strides = [out.stride(0), out.stride(1), out.stride(2)];
    let mut g_plane = vec![0f32; w * h];
    let mut b_plane = vec![0f32; w * h];
    let mut r_plane = vec![0f32; w * h];
    for idx in 0..(w * h) {
        let ipt_in = [f64::from(ip[idx]), f64::from(pp[idx]), f64::from(tp[idx])];
        let ipt = [
            eval_curve_mmr(&mapping.curves[0], pivot_scale, coef_scale, 0, ipt_in),
            eval_curve_mmr(&mapping.curves[1], pivot_scale, coef_scale, 1, ipt_in),
            eval_curve_mmr(&mapping.curves[2], pivot_scale, coef_scale, 2, ipt_in),
        ];
        let d = [ipt[0] - off[0], ipt[1] - off[1], ipt[2] - off[2]];
        let lms_pq = [
            (y2r[0] * d[0] + y2r[1] * d[1] + y2r[2] * d[2]).clamp(0.0, 1.0),
            (y2r[3] * d[0] + y2r[4] * d[1] + y2r[5] * d[2]).clamp(0.0, 1.0),
            (y2r[6] * d[0] + y2r[7] * d[1] + y2r[8] * d[2]).clamp(0.0, 1.0),
        ];
        let lms_c = [pq_eotf(lms_pq[0]), pq_eotf(lms_pq[1]), pq_eotf(lms_pq[2])];
        let lms = [
            r2l[0] * lms_c[0] + r2l[1] * lms_c[1] + r2l[2] * lms_c[2],
            r2l[3] * lms_c[0] + r2l[4] * lms_c[1] + r2l[5] * lms_c[2],
            r2l[6] * lms_c[0] + r2l[7] * lms_c[1] + r2l[8] * lms_c[2],
        ];
        let rgb_lin = [
            LMS_TO_BT2020[0] * lms[0] + LMS_TO_BT2020[1] * lms[1] + LMS_TO_BT2020[2] * lms[2],
            LMS_TO_BT2020[3] * lms[0] + LMS_TO_BT2020[4] * lms[1] + LMS_TO_BT2020[5] * lms[2],
            LMS_TO_BT2020[6] * lms[0] + LMS_TO_BT2020[7] * lms[1] + LMS_TO_BT2020[8] * lms[2],
        ];
        r_plane[idx] = pq_oetf(rgb_lin[0].max(0.0)) as f32;
        g_plane[idx] = pq_oetf(rgb_lin[1].max(0.0)) as f32;
        b_plane[idx] = pq_oetf(rgb_lin[2].max(0.0)) as f32;
    }
    let write_plane = |dst: &mut [u8], stride: usize, vals: &[f32]| {
        for y in 0..h {
            let row = &mut dst[y * stride..y * stride + 4 * w];
            for x in 0..w {
                row[4 * x..4 * x + 4].copy_from_slice(&vals[y * w + x].to_ne_bytes());
            }
        }
    };
    write_plane(out.data_mut(0), strides[0], &g_plane);
    write_plane(out.data_mut(1), strides[1], &b_plane);
    write_plane(out.data_mut(2), strides[2], &r_plane);
    Ok(out)
}

fn curve_floats(curve: &AvDoviReshapingCurve, header: &AvDoviRpuDataHeader) -> Vec<f32> {
    let pivot = 1.0 / f64::from((1u32 << header.bl_bit_depth.clamp(8, 12)) - 1);
    let coef = 1.0 / (1u64 << header.coef_log2_denom.min(32)) as f64;
    let pieces = usize::from(curve.num_pivots)
        .saturating_sub(1)
        .min(AV_DOVI_MAX_PIECES);
    let mut floats = vec![pieces as f32];
    floats.extend(
        curve.pivots[1..]
            .iter()
            .map(|&p| (f64::from(p) * pivot) as f32),
    );
    for p in 0..AV_DOVI_MAX_PIECES {
        let (order, constant, terms) = if curve.mapping_idc[p] == AV_DOVI_MAPPING_MMR {
            let order = usize::from(curve.mmr_order[p].clamp(1, 3));
            (order, curve.mmr_constant[p], curve.mmr_coef[p].concat())
        } else {
            let [constant, first, second] = curve.poly_coef[p];
            let second = if curve.poly_order[p] >= 2 { second } else { 0 };
            (0, constant, vec![first, second])
        };
        floats.push(order as f32);
        floats.push((constant as f64 * coef) as f32);
        floats.extend(
            terms
                .into_iter()
                .chain(std::iter::repeat(0))
                .take(21)
                .map(|c| (c as f64 * coef) as f32),
        );
    }
    floats
}

fn reshaping_floats(
    header: &AvDoviRpuDataHeader,
    mapping: &AvDoviDataMapping,
    color: &AvDoviColorMetadata,
) -> Vec<f32> {
    let to_lms: [f64; 9] = color.rgb_to_lms_matrix.map(q2f);
    let to_rgb = (0..9).map(|i| {
        let (row, column) = (i / 3 * 3, i % 3);
        (0..3)
            .map(|k| LMS_TO_BT2020[row + k] * to_lms[3 * k + column])
            .sum::<f64>()
    });
    let mut floats: Vec<f32> = mapping
        .curves
        .iter()
        .flat_map(|curve| curve_floats(curve, header))
        .collect();
    floats.extend(color.ycc_to_rgb_offset.map(|v| q2f(v) as f32));
    floats.extend(color.ycc_to_rgb_matrix.map(|v| q2f(v) as f32));
    floats.extend(to_rgb.map(|v| v as f32));
    floats
}

type OnGpu = (
    std::sync::Arc<crate::screen::Offscreen>,
    crate::screen::reshape::Reshaper,
);

#[derive(Default)]
pub(crate) struct Reshaper {
    on: Option<OnGpu>,
    failed: bool,
}

impl Reshaper {
    pub(crate) fn reshape(&mut self, f: &mut frame::Video) -> Result<()> {
        match self.on_gpu(f) {
            Some(made) => {
                *f = made;
                Ok(())
            }
            None => reshape(f),
        }
    }

    fn on_gpu(&mut self, f: &frame::Video) -> Option<frame::Video> {
        if self.failed {
            return None;
        }
        // SAFETY: reads the AVDOVIMetadata of `f`, which lives as long as `f`.
        let floats = unsafe {
            let sd = ffi::av_frame_get_side_data(f.as_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA);
            if sd.is_null() || (*sd).size < std::mem::size_of::<AvDoviMetadata>() {
                return None;
            }
            let meta = (*sd).data as *const AvDoviMetadata;
            reshaping_floats(
                &*dovi_header(meta),
                &*dovi_mapping(meta),
                &*dovi_color(meta),
            )
        };
        let on = crate::screen::offscreen().ok()?;
        if !crate::screen::reshape::Reshaper::takes(&on.gpu, f) {
            return None;
        }
        if (self.on.as_ref()).is_some_and(|(was, _)| !std::sync::Arc::ptr_eq(was, &on)) {
            self.on = None;
        }
        let (_, reshaper) = (self.on).get_or_insert_with(|| (on.clone(), Default::default()));
        match reshaper.reshaped(&on.gpu, f, &floats) {
            Ok(made) => Some(made),
            Err(e) => {
                eprintln!("vidcut: Dolby Vision pictures are reshaped on the CPU: {e}");
                (self.failed, self.on) = (true, None);
                None
            }
        }
    }
}

pub fn reshape(f: &mut frame::Video) -> Result<()> {
    // SAFETY: reads the AVDOVIMetadata of `f`, which lives until `f` takes the reshaped picture.
    unsafe {
        let sd = ffi::av_frame_get_side_data(f.as_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA);
        if sd.is_null() || (*sd).size < std::mem::size_of::<AvDoviMetadata>() {
            return Ok(());
        }
        let meta = (*sd).data as *const AvDoviMetadata;
        *f = reshaped(
            f,
            &*dovi_header(meta),
            &*dovi_mapping(meta),
            &*dovi_color(meta),
        )?;
    }
    Ok(())
}

struct BitWriter {
    bytes: Vec<u8>,
    bits: usize,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(128),
            bits: 0,
        }
    }

    fn put(&mut self, value: u64, n: u32) {
        for i in (0..n).rev() {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let bit = ((value >> i) & 1) as u8;
            *self.bytes.last_mut().expect("pushed") |= bit << (7 - (self.bits % 8));
            self.bits += 1;
        }
    }

    fn put_s(&mut self, value: i32, n: u32) {
        let mask = if n == 32 {
            u64::from(u32::MAX)
        } else {
            (1u64 << n) - 1
        };
        self.put((i64::from(value) as u64) & mask, n);
    }

    fn put_ue(&mut self, value: u32) {
        let code = u64::from(value) + 1;
        let bits = 64 - code.leading_zeros();
        let zeros = bits - 1;
        if zeros > 0 {
            self.put(0, zeros);
        }
        self.put(code, bits);
    }

    fn put_se(&mut self, value: i32) {
        let code = if value <= 0 {
            (-2i64 * i64::from(value)) as u32
        } else {
            (2i64 * i64::from(value) - 1) as u32
        };
        self.put_ue(code);
    }

    fn align(&mut self) {
        let rem = self.bits % 8;
        if rem != 0 {
            self.put(0, (8 - rem) as u32);
        }
    }

    fn put_varbits(&mut self, value: usize, n: u32) {
        let base = 1usize << n;
        if value >= base {
            self.put_varbits((value >> n) - 1, n);
            self.put(1, 1);
            self.put((value & (base - 1)) as u64, n);
        } else {
            self.put(value as u64, n);
        }
    }
}

fn crc32_mpeg2(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            if crc & 0x8000_0000 != 0 {
                crc = (crc << 1) ^ 0x04C1_1DB7;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

fn rescale_coef(value: i64, src_denom: u32, dst_denom: u32) -> i64 {
    if src_denom > dst_denom {
        let shift = src_denom - dst_denom;
        let half = 1i64 << (shift - 1);
        if value >= 0 {
            value.saturating_add(half) >> shift
        } else {
            value.saturating_sub(half) / (1i64 << shift)
        }
    } else if dst_denom > src_denom {
        value.saturating_mul(1i64 << (dst_denom - src_denom))
    } else {
        value
    }
}

fn put_fixed_coef(w: &mut BitWriter, value: i64, src_denom: u32, dst_denom: u32) {
    let scaled = rescale_coef(value, src_denom, dst_denom);
    let ipart = (scaled >> dst_denom) as i32;
    let fpart = (scaled as u64) & ((1u64 << dst_denom) - 1);
    w.put_se(ipart);
    w.put(fpart, dst_denom);
}

fn put_primaries(w: &mut BitWriter, desc: &AvColorPrimariesDesc) {
    let s15 = |q: ffi::AVRational| -> i32 {
        (q2f(q) * 32_768.0)
            .round()
            .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i32
    };
    for xy in [desc.r, desc.g, desc.b, desc.wp] {
        w.put_s(s15(xy.x), 16);
        w.put_s(s15(xy.y), 16);
    }
}

fn encode_ext_block(block: &AvDoviDmData) -> Option<(u8, Vec<u8>)> {
    let mut b = BitWriter::new();
    // SAFETY: union variant is selected strictly by `block.level`.
    unsafe {
        match block.level {
            1 => {
                let d = block.u.l1;
                b.put(u64::from(d.min_pq), 12);
                b.put(u64::from(d.max_pq), 12);
                b.put(u64::from(d.avg_pq), 12);
            }
            2 => {
                let d = block.u.l2;
                b.put(u64::from(d.target_max_pq), 12);
                b.put(u64::from(d.trim_slope), 12);
                b.put(u64::from(d.trim_offset), 12);
                b.put(u64::from(d.trim_power), 12);
                b.put(u64::from(d.trim_chroma_weight), 12);
                b.put(u64::from(d.trim_saturation_gain), 12);
                b.put_s(i32::from(d.ms_weight), 13);
            }
            3 => {
                let d = block.u.l3;
                b.put(u64::from(d.min_pq_offset), 12);
                b.put(u64::from(d.max_pq_offset), 12);
                b.put(u64::from(d.avg_pq_offset), 12);
            }
            4 => {
                let d = block.u.l4;
                b.put(u64::from(d.anchor_pq), 12);
                b.put(u64::from(d.anchor_power), 12);
            }
            5 => {
                let d = block.u.l5;
                b.put(u64::from(d.left_offset), 13);
                b.put(u64::from(d.right_offset), 13);
                b.put(u64::from(d.top_offset), 13);
                b.put(u64::from(d.bottom_offset), 13);
            }
            6 => {
                let d = block.u.l6;
                b.put(u64::from(d.max_luminance), 16);
                b.put(u64::from(d.min_luminance), 16);
                b.put(u64::from(d.max_cll), 16);
                b.put(u64::from(d.max_fall), 16);
            }
            8 => {
                let d = block.u.l8;
                b.put(u64::from(d.target_display_index), 8);
                b.put(u64::from(d.trim_slope), 12);
                b.put(u64::from(d.trim_offset), 12);
                b.put(u64::from(d.trim_power), 12);
                b.put(u64::from(d.trim_chroma_weight), 12);
                b.put(u64::from(d.trim_saturation_gain), 12);
                b.put(u64::from(d.ms_weight), 12);
                b.put(u64::from(d.target_mid_contrast), 12);
                b.put(u64::from(d.clip_trim), 12);
                for v in d.saturation_vector_field {
                    b.put(u64::from(v), 8);
                }
                for v in d.hue_vector_field {
                    b.put(u64::from(v), 8);
                }
            }
            9 => {
                let d = block.u.l9;
                b.put(u64::from(d.source_primary_index), 8);
                if d.source_primary_index == 255 {
                    put_primaries(&mut b, &d.source_display_primaries);
                }
            }
            10 => {
                let d = block.u.l10;
                b.put(u64::from(d.target_display_index), 8);
                b.put(u64::from(d.target_max_pq), 12);
                b.put(u64::from(d.target_min_pq), 12);
                b.put(u64::from(d.target_primary_index), 8);
                if d.target_primary_index == 255 {
                    put_primaries(&mut b, &d.target_display_primaries);
                }
            }
            11 => {
                let d = block.u.l11;
                b.put(u64::from(d.content_type), 8);
                b.put(u64::from(d.whitepoint & 0x0F), 4);
                b.put(u64::from(d.reference_mode_flag & 1), 1);
                b.put(0, 3);
                b.put(u64::from(d.sharpness & 0x03), 2);
                b.put(u64::from(d.noise_reduction & 0x03), 2);
                b.put(u64::from(d.mpeg_noise_reduction & 0x03), 2);
                b.put(u64::from(d.frame_rate_conversion & 0x03), 2);
                b.put(u64::from(d.brightness & 0x03), 2);
                b.put(u64::from(d.color & 0x03), 2);
                b.put(0, 4);
            }
            254 => {
                let d = block.u.l254;
                b.put(u64::from(d.dm_mode), 8);
                b.put(u64::from(d.dm_version_index), 8);
            }
            255 => {
                let d = block.u.l255;
                b.put(u64::from(d.dm_run_mode), 8);
                b.put(u64::from(d.dm_run_version), 8);
                for v in d.dm_debug {
                    b.put(u64::from(v), 8);
                }
            }
            _ => return None,
        }
    }
    b.align();
    Some((block.level, b.bytes))
}

fn is_dm_v1(level: u8) -> bool {
    matches!(level, 1..=6 | 255)
}

pub fn rpu_from_frame(f: &frame::Video) -> Option<Vec<u8>> {
    // SAFETY: reads FFmpeg-owned AVDOVIMetadata side data from `f`.
    unsafe {
        let sd = ffi::av_frame_get_side_data(f.as_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA);
        if sd.is_null() || (*sd).size < std::mem::size_of::<AvDoviMetadata>() {
            return None;
        }
        let meta = (*sd).data as *const AvDoviMetadata;
        let header = &*dovi_header(meta);
        let mapping = &*dovi_mapping(meta);
        let color = &*dovi_color(meta);
        let bl_bits = u32::from(header.bl_bit_depth.clamp(8, 16));
        let el_bits = u32::from(header.el_bit_depth.clamp(8, 16));
        let vdr_bits = u32::from(header.vdr_bit_depth.clamp(8, 16));
        let src_denom = u32::from(header.coef_log2_denom.min(32));
        let denom = src_denom.clamp(1, 23);

        let mut w = BitWriter::new();
        w.put(2, 6);
        w.put(18, 11);
        w.put(u64::from(header.vdr_rpu_profile), 4);
        w.put(u64::from(header.vdr_rpu_level), 4);
        w.put(1, 1);
        w.put(0, 1);
        w.put(0, 2);
        w.put_ue(denom);
        w.put(u64::from(header.vdr_rpu_normalized_idc & 3), 2);
        w.put(u64::from(header.bl_video_full_range_flag & 1), 1);
        w.put_ue(bl_bits - 8);
        w.put_ue(el_bits - 8);
        w.put_ue(vdr_bits - 8);
        w.put(0, 1);
        w.put(0, 3);
        w.put(0, 1);
        w.put(1, 1);
        w.put(1, 1);
        w.put(0, 1);
        w.put_ue(u32::from(mapping.vdr_rpu_id));

        w.put_ue(u32::from(mapping.mapping_color_space));
        w.put_ue(u32::from(mapping.mapping_chroma_format_idc));
        for curve in &mapping.curves {
            let np = usize::from(curve.num_pivots).clamp(2, AV_DOVI_MAX_PIECES + 1);
            w.put_ue((np - 2) as u32);
            let mut prev = 0u16;
            for &cur in curve.pivots.iter().take(np) {
                w.put(u64::from(cur.saturating_sub(prev)), bl_bits);
                prev = cur;
            }
        }
        w.put_ue(mapping.num_x_partitions.saturating_sub(1));
        w.put_ue(mapping.num_y_partitions.saturating_sub(1));
        for curve in &mapping.curves {
            let pieces = usize::from(curve.num_pivots).clamp(2, AV_DOVI_MAX_PIECES + 1) - 1;
            for p in 0..pieces {
                let is_mmr = curve.mapping_idc[p] == AV_DOVI_MAPPING_MMR;
                w.put_ue(u32::from(is_mmr));
                if is_mmr {
                    let order = usize::from(curve.mmr_order[p].clamp(1, 3));
                    w.put((order - 1) as u64, 2);
                    put_fixed_coef(&mut w, curve.mmr_constant[p], src_denom, denom);
                    for row in curve.mmr_coef[p].iter().take(order) {
                        for &c in row {
                            put_fixed_coef(&mut w, c, src_denom, denom);
                        }
                    }
                } else {
                    let order = usize::from(curve.poly_order[p].clamp(1, 2));
                    w.put_ue((order - 1) as u32);
                    if order == 1 {
                        w.put(0, 1);
                    }
                    for &c in curve.poly_coef[p].iter().take(order + 1) {
                        put_fixed_coef(&mut w, c, src_denom, denom);
                    }
                }
            }
        }

        w.put_ue(u32::from(color.dm_metadata_id));
        w.put_ue(u32::from(color.dm_metadata_id));
        w.put_ue(u32::from(color.scene_refresh_flag));
        for q in color.ycc_to_rgb_matrix {
            let v = (q2f(q) * 8192.0)
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i32;
            w.put_s(v, 16);
        }
        for q in color.ycc_to_rgb_offset {
            let v = (q2f(q) * (1u64 << 28) as f64)
                .round()
                .clamp(0.0, f64::from(u32::MAX)) as u64;
            w.put(v, 32);
        }
        for q in color.rgb_to_lms_matrix {
            let v = (q2f(q) * 16_384.0)
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i32;
            w.put_s(v, 16);
        }
        w.put(u64::from(color.signal_eotf), 16);
        w.put(u64::from(color.signal_eotf_param0), 16);
        w.put(u64::from(color.signal_eotf_param1), 16);
        w.put(u64::from(color.signal_eotf_param2), 32);
        w.put(u64::from(color.signal_bit_depth), 5);
        w.put(u64::from(color.signal_color_space), 2);
        w.put(u64::from(color.signal_chroma_format), 2);
        w.put(u64::from(color.signal_full_range_flag), 2);
        w.put(u64::from(color.source_min_pq), 12);
        w.put(u64::from(color.source_max_pq), 12);
        w.put(u64::from(color.source_diagonal), 10);

        let n_ext = (*meta).num_ext_blocks.max(0) as usize;
        let mut v1 = Vec::new();
        let mut v2 = Vec::new();
        for i in 0..n_ext {
            let block = &*dovi_ext(meta, i);
            if let Some(encoded) = encode_ext_block(block) {
                if is_dm_v1(encoded.0) {
                    v1.push(encoded);
                } else {
                    v2.push(encoded);
                }
            }
        }
        w.put_ue(v1.len() as u32);
        w.align();
        for (level, payload) in &v1 {
            w.put_ue(payload.len() as u32);
            w.put(u64::from(*level), 8);
            for &byte in payload {
                w.put(u64::from(byte), 8);
            }
        }
        if !v2.is_empty() {
            w.put_ue(v2.len() as u32);
            w.align();
            for (level, payload) in &v2 {
                w.put_ue(payload.len() as u32);
                w.put(u64::from(*level), 8);
                for &byte in payload {
                    w.put(u64::from(byte), 8);
                }
            }
        }
        w.align();
        let crc = crc32_mpeg2(&w.bytes);
        let mut out = w.bytes;
        out.extend_from_slice(&crc.to_be_bytes());
        Some(out)
    }
}

fn hevc_with_rpu(data: &[u8], rpu: &[u8]) -> Option<Vec<u8>> {
    let (annex_b, units) = crate::hdr::nal_units(data)?;
    let tid1 = units
        .iter()
        .find(|&&(_, s, e)| e > s + 1 && (data[s] >> 1) & 0x3F < 32)
        .map_or(1, |&(_, s, _)| (data[s + 1] & 0x07).max(1));
    let mut rbsp = Vec::with_capacity(rpu.len() + 1);
    rbsp.extend_from_slice(rpu);
    rbsp.push(0x80);
    let mut nal = Vec::with_capacity(rbsp.len() + 8);
    nal.push(62 << 1);
    nal.push(tid1);
    nal.push(0x19);
    nal.extend(crate::hdr::escape(&rbsp));
    let insert_at = units
        .iter()
        .rev()
        .take_while(|&&(_, s, e)| e > s && matches!((data[s] >> 1) & 0x3F, 36 | 37))
        .last()
        .map_or(data.len(), |&(prefix, _, _)| prefix);
    let mut out = Vec::with_capacity(data.len() + nal.len() + 4);
    out.extend_from_slice(&data[..insert_at]);
    if annex_b {
        out.extend_from_slice(&[0, 0, 0, 1]);
    } else {
        out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
    }
    out.extend_from_slice(&nal);
    out.extend_from_slice(&data[insert_at..]);
    Some(out)
}

fn av1_dovi_obu(rpu: &[u8]) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.put(u64::from(EMDF_HEADER), 27);
    w.put_varbits(rpu.len() + 1, 8);
    w.put(0, 1);
    for &b in rpu {
        w.put(u64::from(b), 8);
    }
    w.put(0x80, 8);
    w.put(0, 5);
    w.put(1, 2);
    w.put(0, 2);
    w.put(0, 8);
    let pad = (8 - (w.bits % 8)) % 8;
    if pad > 0 {
        w.put((1u64 << pad) - 1, pad as u32);
    }
    let mut payload = Vec::with_capacity(1 + DOVI_T35_PREFIX.len() + w.bytes.len() + 1);
    crate::hdr::leb128(4, &mut payload);
    payload.extend_from_slice(&DOVI_T35_PREFIX);
    payload.extend_from_slice(&w.bytes);
    payload.push(0x80);
    let mut obu = vec![(5 << 3) | 0x02];
    crate::hdr::leb128(payload.len(), &mut obu);
    obu.extend(payload);
    obu
}

fn av1_with_rpu(data: &[u8], rpu: &[u8]) -> Option<Vec<u8>> {
    let first = crate::hdr::obus(data)?
        .into_iter()
        .find(|&(kind, ..)| kind == 3 || kind == 6)?
        .1;
    let obu = av1_dovi_obu(rpu);
    let mut out = Vec::with_capacity(data.len() + obu.len());
    out.extend_from_slice(&data[..first]);
    out.extend_from_slice(&obu);
    out.extend_from_slice(&data[first..]);
    Some(out)
}

pub fn insert_dolby_vision(packet: &mut ffmpeg::Packet, id: codec::Id, rpu: &[u8]) -> Result<()> {
    let Some(data) = packet.data() else {
        return Ok(());
    };
    let out = match id {
        codec::Id::HEVC => hevc_with_rpu(data, rpu),
        codec::Id::AV1 => av1_with_rpu(data, rpu),
        _ => return Ok(()),
    }
    .ok_or_else(|| Error::Invalid("no picture in the packet for Dolby Vision".into()))?;
    use ffmpeg::packet::{Mut, Ref};
    let mut new = ffmpeg::Packet::copy(&out);
    // SAFETY: copies packet timestamps and flags from `packet` to `new`.
    if unsafe { ffi::av_packet_copy_props(new.as_mut_ptr(), packet.as_ptr()) } < 0 {
        return Err(Error::Invalid("out of memory for Dolby Vision".into()));
    }
    *packet = new;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpeg::encoder;

    fn read_l1(f: &frame::Video) -> Option<(u16, u16, u16)> {
        // SAFETY: reads FFmpeg-allocated AVDOVIMetadata side data on `f`.
        unsafe {
            let sd = ffi::av_frame_get_side_data(f.as_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA);
            if sd.is_null() {
                return None;
            }
            let meta = (*sd).data as *const AvDoviMetadata;
            for i in 0..(*meta).num_ext_blocks.max(0) as usize {
                let ext = &*dovi_ext(meta, i);
                if ext.level == 1 {
                    let l1 = ext.u.l1;
                    return Some((l1.min_pq, l1.max_pq, l1.avg_pq));
                }
            }
            None
        }
    }

    fn encode_one(codec_name: &str, id: codec::Id, rpu: &[u8]) -> Option<frame::Video> {
        crate::init();
        let codec = encoder::find_by_name(codec_name)?;
        let ctx = codec::context::Context::new_with_codec(codec);
        let mut enc = ctx.encoder().video().ok()?;
        enc.set_width(64);
        enc.set_height(64);
        enc.set_format(format::Pixel::YUV420P10LE);
        enc.set_time_base((1, 24));
        enc.set_frame_rate(Some((24, 1)));
        let mut opts = ffmpeg::Dictionary::new();
        if codec_name == "libx265" {
            opts.set("log-level", "none");
        }
        let mut enc = enc.open_with(opts).ok()?;
        let mut f = frame::Video::new(format::Pixel::YUV420P10LE, 64, 64);
        f.set_pts(Some(0));
        for p in 0..3 {
            f.data_mut(p).fill(0);
        }
        enc.send_frame(&f).ok()?;
        enc.send_eof().ok()?;
        let mut pkt = ffmpeg::Packet::empty();
        enc.receive_packet(&mut pkt).ok()?;
        insert_dolby_vision(&mut pkt, id, rpu).ok()?;
        let dec_codec = crate::ffmpeg::decoder::find(id)?;
        let dec_ctx = codec::context::Context::new_with_codec(dec_codec);
        let mut dec = dec_ctx.decoder().video().ok()?;
        dec.send_packet(&pkt).ok()?;
        dec.send_eof().ok()?;
        let mut out = frame::Video::empty();
        dec.receive_frame(&mut out).ok()?;
        Some(out)
    }

    #[test]
    fn hevc_rpu_roundtrips_through_ffmpeg_decoder() {
        let mut src = frame::Video::new(format::Pixel::YUV420P10LE, 64, 64);
        let light = FrameLight {
            min: 0.005,
            max: 1000.0,
            average_pq: 0.5,
            ..Default::default()
        };
        synthesize(&mut src, light, Hdr::Pq, None).unwrap();
        let rpu = rpu_from_frame(&src).unwrap();
        let decoded = encode_one("libx265", codec::Id::HEVC, &rpu).unwrap();
        assert_eq!(read_l1(&decoded), Some((62, 3079, 2048)));
    }

    #[test]
    fn av1_rpu_roundtrips_through_ffmpeg_decoder() {
        let mut src = frame::Video::new(format::Pixel::YUV420P10LE, 64, 64);
        let light = FrameLight {
            min: 0.005,
            max: 1000.0,
            average_pq: 0.5,
            ..Default::default()
        };
        synthesize(&mut src, light, Hdr::Pq, None).unwrap();
        let rpu = rpu_from_frame(&src).unwrap();
        let decoded = encode_one("libsvtav1", codec::Id::AV1, &rpu).unwrap();
        assert_eq!(read_l1(&decoded), Some((62, 3079, 2048)));
    }

    #[test]
    fn profile5_iptpqc2_reshapes_neutral_gray_to_pq_bt2020() {
        let mut f = frame::Video::new(format::Pixel::YUV420P10LE, 4, 4);
        for plane in 0..3 {
            let val: u16 = 512;
            let stride = f.stride(plane);
            let h = if plane == 0 { 4 } else { 2 };
            let w = if plane == 0 { 4 } else { 2 };
            let data = f.data_mut(plane);
            for y in 0..h {
                for x in 0..w {
                    data[y * stride + 2 * x..y * stride + 2 * x + 2]
                        .copy_from_slice(&val.to_le_bytes());
                }
            }
        }
        // SAFETY: constructs a Profile 5 AVDOVIMetadata for unit test verification.
        unsafe {
            let (meta, size) = output_metadata(Hdr::Pq).unwrap();
            (*dovi_header_mut(meta)).vdr_rpu_profile = 0;
            (*dovi_header_mut(meta)).bl_video_full_range_flag = 1;
            let c = &mut *dovi_color_mut(meta);
            c.ycc_to_rgb_matrix = [
                ffi::AVRational { num: 1, den: 1 },
                ffi::AVRational { num: 0, den: 1 },
                ffi::AVRational { num: 0, den: 1 },
                ffi::AVRational { num: 1, den: 1 },
                ffi::AVRational { num: 0, den: 1 },
                ffi::AVRational { num: 0, den: 1 },
                ffi::AVRational { num: 1, den: 1 },
                ffi::AVRational { num: 0, den: 1 },
                ffi::AVRational { num: 0, den: 1 },
            ];
            c.ycc_to_rgb_offset = [
                ffi::AVRational { num: 0, den: 1 },
                ffi::AVRational { num: 1, den: 2 },
                ffi::AVRational { num: 1, den: 2 },
            ];
            let ext = &mut *dovi_ext_mut(meta, 0);
            ext.level = 1;
            ext.u.l1 = AvDoviDmLevel1 {
                min_pq: 0,
                max_pq: 3079,
                avg_pq: 2048,
            };
            (*meta).num_ext_blocks = 1;
            attach_dovi_metadata(&mut f, meta, size).unwrap();
        }
        reshape(&mut f).unwrap();
        assert_eq!(f.format(), format::Pixel::GBRPF32LE);
        assert!(carry(&mut f, Hdr::Pq).unwrap());
        assert_eq!(read_l1(&f), Some((0, 3079, 2048)));
        let r = f32::from_ne_bytes(f.data(2)[0..4].try_into().unwrap());
        let g = f32::from_ne_bytes(f.data(0)[0..4].try_into().unwrap());
        let b = f32::from_ne_bytes(f.data(1)[0..4].try_into().unwrap());
        assert!((r - 512.0 / 1023.0).abs() < 1e-3, "r={r}");
        assert!((g - 512.0 / 1023.0).abs() < 1e-3, "g={g}");
        assert!((b - 512.0 / 1023.0).abs() < 1e-3, "b={b}");
    }

    #[test]
    fn profile7_adapts_to_profile81_and_roundtrips_dm_blocks() {
        let mut f = frame::Video::new(format::Pixel::YUV420P10LE, 64, 64);
        // SAFETY: builds Profile 7 AVDOVIMetadata with DMv1 and DMv2 extension blocks.
        unsafe {
            let (meta, size) = output_metadata(Hdr::Pq).unwrap();
            (*dovi_header_mut(meta)).vdr_rpu_profile = 0;
            (*dovi_header_mut(meta)).disable_residual_flag = 0;
            (*dovi_mapping_mut(meta)).nlq_method_idc = 0;

            let e0 = &mut *dovi_ext_mut(meta, 0);
            e0.level = 1;
            e0.u.l1 = AvDoviDmLevel1 {
                min_pq: 12,
                max_pq: 3200,
                avg_pq: 1500,
            };
            let e1 = &mut *dovi_ext_mut(meta, 1);
            e1.level = 5;
            e1.u.l5 = AvDoviDmLevel5 {
                left_offset: 0,
                right_offset: 0,
                top_offset: 138,
                bottom_offset: 138,
            };
            let e2 = &mut *dovi_ext_mut(meta, 2);
            e2.level = 6;
            e2.u.l6 = AvDoviDmLevel6 {
                max_luminance: 4000,
                min_luminance: 50,
                max_cll: 1000,
                max_fall: 400,
            };
            let e3 = &mut *dovi_ext_mut(meta, 3);
            e3.level = 254;
            e3.u.l254 = AvDoviDmLevel254 {
                dm_mode: 0,
                dm_version_index: 2,
            };
            (*meta).num_ext_blocks = 4;
            attach_dovi_metadata(&mut f, meta, size).unwrap();
        }
        assert!(carry(&mut f, Hdr::Pq).unwrap());
        let rpu = rpu_from_frame(&f).unwrap();
        let decoded = encode_one("libx265", codec::Id::HEVC, &rpu).unwrap();
        assert_eq!(read_l1(&decoded), Some((12, 3200, 1500)));
        // SAFETY: verifies preserved DMv1 L5/L6 and DMv2 L254 blocks on decoded frame.
        unsafe {
            let sd = ffi::av_frame_get_side_data(decoded.as_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA);
            assert!(!sd.is_null());
            let meta = (*sd).data as *const AvDoviMetadata;
            let mut levels: Vec<u8> = (0..(*meta).num_ext_blocks.max(0) as usize)
                .map(|i| (*dovi_ext(meta, i)).level)
                .collect();
            levels.sort_unstable();
            assert_eq!(levels, vec![1, 5, 6, 254]);
        }
    }

    #[test]
    fn profile5_iptpqc2_reshapes_chromatic_sample_and_denom32() {
        let mut f = frame::Video::new(format::Pixel::YUV444P10LE, 2, 2);
        let codes: [u16; 3] = [557, 696, 750];
        for (plane, &val) in codes.iter().enumerate() {
            let stride = f.stride(plane);
            let data = f.data_mut(plane);
            for y in 0..2 {
                for x in 0..2 {
                    data[y * stride + 2 * x..y * stride + 2 * x + 2]
                        .copy_from_slice(&val.to_le_bytes());
                }
            }
        }
        // SAFETY: constructs a Profile 5 AVDOVIMetadata with denom 32 and IPTPQc2 matrices.
        unsafe {
            let (meta, size) = output_metadata(Hdr::Pq).unwrap();
            let h = &mut *dovi_header_mut(meta);
            h.vdr_rpu_profile = 0;
            h.bl_video_full_range_flag = 1;
            h.coef_log2_denom = 32;
            let m = &mut *dovi_mapping_mut(meta);
            for curve in &mut m.curves {
                curve.poly_coef[0][1] = 1i64 << 32;
            }
            let c = &mut *dovi_color_mut(meta);
            let y2r = [8192, 799, 1681, 8192, -933, 1091, 8192, 267, -5545];
            c.ycc_to_rgb_matrix = y2r.map(|num| ffi::AVRational { num, den: 8192 });
            c.ycc_to_rgb_offset = [
                ffi::AVRational { num: 0, den: 1 },
                ffi::AVRational { num: 1, den: 2 },
                ffi::AVRational { num: 1, den: 2 },
            ];
            let r2l = [17081, -349, -349, -349, 17081, -349, -349, -349, 17081];
            c.rgb_to_lms_matrix = r2l.map(|num| ffi::AVRational { num, den: 16_384 });
            (*meta).num_ext_blocks = 0;
            attach_dovi_metadata(&mut f, meta, size).unwrap();
        }
        reshape(&mut f).unwrap();
        assert_eq!(f.format(), format::Pixel::GBRPF32LE);
        let g = f32::from_ne_bytes(f.data(0)[0..4].try_into().unwrap());
        let b = f32::from_ne_bytes(f.data(1)[0..4].try_into().unwrap());
        let r = f32::from_ne_bytes(f.data(2)[0..4].try_into().unwrap());
        assert!((r - 0.677_014_1).abs() < 1e-3, "r={r}");
        assert!((g - 0.508_254_3).abs() < 1e-3, "g={g}");
        assert!((b - 0.357_062_5).abs() < 1e-3, "b={b}");
    }

    #[test]
    fn profile5_rejects_unsupported_pixel_format() {
        let mut f = frame::Video::new(format::Pixel::RGB24, 4, 4);
        // SAFETY: constructs minimal Profile 5 AVDOVIMetadata for error propagation test.
        unsafe {
            let (meta, size) = output_metadata(Hdr::Pq).unwrap();
            attach_dovi_metadata(&mut f, meta, size).unwrap();
        }
        assert!(reshape(&mut f).is_err());
        assert_eq!(f.format(), format::Pixel::RGB24);
    }

    #[test]
    fn rpu_roundtrips_level11_denom32_and_explicit_filter_flags() {
        let mut f = frame::Video::new(format::Pixel::YUV420P10LE, 64, 64);
        // SAFETY: builds Profile 8.1 AVDOVIMetadata with denom 32, explicit filter flags, and DMv2 L11.
        unsafe {
            let (meta, size) = output_metadata(Hdr::Pq).unwrap();
            let h = &mut *dovi_header_mut(meta);
            h.coef_log2_denom = 32;
            h.chroma_resampling_explicit_filter_flag = 1;
            h.spatial_resampling_filter_flag = 1;
            h.el_spatial_resampling_filter_flag = 1;
            let m = &mut *dovi_mapping_mut(meta);
            m.curves[0].poly_coef[0][0] = -(1i64 << 30);
            m.curves[0].poly_coef[0][1] = (1i64 << 32) + (1i64 << 30);
            m.curves[1].poly_coef[0][1] = 1i64 << 32;
            m.curves[2].poly_coef[0][1] = 1i64 << 32;
            let e0 = &mut *dovi_ext_mut(meta, 0);
            e0.level = 1;
            e0.u.l1 = AvDoviDmLevel1 {
                min_pq: 10,
                max_pq: 3000,
                avg_pq: 1400,
            };
            let e1 = &mut *dovi_ext_mut(meta, 1);
            e1.level = 254;
            e1.u.l254 = AvDoviDmLevel254 {
                dm_mode: 0,
                dm_version_index: 2,
            };
            let e2 = &mut *dovi_ext_mut(meta, 2);
            e2.level = 11;
            e2.u.l11 = AvDoviDmLevel11 {
                content_type: 0xA5,
                whitepoint: 0xB,
                reference_mode_flag: 1,
                sharpness: 0,
                noise_reduction: 0,
                mpeg_noise_reduction: 0,
                frame_rate_conversion: 0,
                brightness: 0,
                color: 0,
            };
            let e3 = &mut *dovi_ext_mut(meta, 3);
            e3.level = 11;
            e3.u.l11 = AvDoviDmLevel11 {
                content_type: 3,
                whitepoint: 4,
                reference_mode_flag: 0,
                sharpness: 3,
                noise_reduction: 3,
                mpeg_noise_reduction: 3,
                frame_rate_conversion: 3,
                brightness: 3,
                color: 3,
            };
            (*meta).num_ext_blocks = 4;
            attach_dovi_metadata(&mut f, meta, size).unwrap();
        }
        let rpu = rpu_from_frame(&f).unwrap();
        let decoded = encode_one("libx265", codec::Id::HEVC, &rpu).unwrap();
        assert_eq!(read_l1(&decoded), Some((10, 3000, 1400)));
        // SAFETY: reads decoded RPU header, curve coefficients, and DMv2 Level 11 blocks from FFmpeg.
        unsafe {
            let sd = ffi::av_frame_get_side_data(decoded.as_ptr(), Sd::AV_FRAME_DATA_DOVI_METADATA);
            assert!(!sd.is_null());
            let meta = (*sd).data as *const AvDoviMetadata;
            let h = &*dovi_header(meta);
            assert_eq!(h.coef_log2_denom, 23);
            assert_eq!(h.chroma_resampling_explicit_filter_flag, 0);
            let m = &*dovi_mapping(meta);
            assert_eq!(m.curves[0].poly_coef[0][0], -(1i64 << 21));
            assert_eq!(m.curves[0].poly_coef[0][1], (1i64 << 23) + (1i64 << 21));
            assert_eq!(m.curves[1].poly_coef[0][1], 1i64 << 23);
            let l11s: Vec<(u8, u8, u8)> = (0..(*meta).num_ext_blocks.max(0) as usize)
                .map(|i| &*dovi_ext(meta, i))
                .filter(|e| e.level == 11)
                .map(|e| {
                    let d = e.u.l11;
                    (d.content_type, d.whitepoint, d.reference_mode_flag)
                })
                .collect();
            assert_eq!(l11s, vec![(0xA5, 0xB, 1), (3, 4, 0)]);
        }
    }
}
