const PQ_M1: f32 = 0.1593017578125;
const PQ_M2: f32 = 78.84375;
const PQ_C1: f32 = 0.8359375;
const PQ_C2: f32 = 18.8515625;
const PQ_C3: f32 = 18.6875;
const HLG_A: f32 = 0.17883277;
const HLG_B: f32 = 0.28466892;
const HLG_C: f32 = 0.55991073;
const DI_A: f32 = 0.0075;
const DI_B: f32 = 7.0;
const DI_C: f32 = 0.07329248;
const DI_M: f32 = 10.44426855;
const DI_LIN_CUT: f32 = 0.00262409;
const DI_LOG_CUT: f32 = 0.02740668;
const DI_PEAK_NITS: f32 = 20300.0;
const MODEL_KNEE: f32 = 100.0;

fn spow(x: f32, e: f32) -> f32 {
    return select(pow(max(x, 1e-30), e), 0.0, x <= 0.0);
}

fn sdr_from_nits(nits: f32, peak: f32) -> f32 {
    let l = clamp(nits, 0.0, peak);
    let r = clamp((l * (peak + MODEL_KNEE)) / (peak * (l + MODEL_KNEE)), 0.0, 1.0);
    return spow(r, 1.0 / 2.4);
}

fn nits_from_sdr(u: f32, peak: f32) -> f32 {
    let r = spow(clamp(u, 0.0, 1.0), 2.4);
    let den = max(peak + MODEL_KNEE - r * peak, 1e-6);
    return clamp((r * MODEL_KNEE * peak) / den, 0.0, peak);
}

fn pq_to_nits(c: f32) -> f32 {
    let p = spow(clamp(c, 0.0, 1.0), 1.0 / PQ_M2);
    let num = max(p - PQ_C1, 0.0);
    let den = max(PQ_C2 - PQ_C3 * p, 1e-30);
    return spow(num / den, 1.0 / PQ_M1) * 10000.0;
}

fn nits_to_pq(nits: f32) -> f32 {
    let y = spow(clamp(nits / 10000.0, 0.0, 1.0), PQ_M1);
    return spow((PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y), PQ_M2);
}

fn hlg_to_nits(c: f32) -> f32 {
    let e = clamp(c, 0.0, 1.0);
    let s = select((exp((e - HLG_C) / HLG_A) + HLG_B) / 12.0, e * e / 3.0, e <= 0.5);
    return spow(s, 1.2) * 1000.0;
}

fn nits_to_hlg(nits: f32) -> f32 {
    let s = spow(clamp(nits / 1000.0, 0.0, 1.0), 1.0 / 1.2);
    return select(
        HLG_A * log(max(12.0 * s - HLG_B, 1e-30)) + HLG_C,
        sqrt(max(3.0 * s, 0.0)),
        s <= 1.0 / 12.0,
    );
}

fn di_to_nits(c: f32) -> f32 {
    let e = clamp(c, 0.0, 1.0);
    let l = select(exp2(e / DI_C - DI_B) - DI_A, e / DI_M, e <= DI_LOG_CUT);
    return max(l, 0.0) * 203.0;
}

fn nits_to_di(nits: f32) -> f32 {
    let l = max(nits, 0.0) / 203.0;
    return clamp(
        select((log2(max(l + DI_A, 1e-30)) + DI_B) * DI_C, l * DI_M, l <= DI_LIN_CUT),
        0.0,
        1.0,
    );
}

fn space_peak(space: u32) -> f32 {
    if (space == 1u) {
        return 10000.0;
    }
    if (space == 2u) {
        return 1000.0;
    }
    if (space == 3u) {
        return DI_PEAK_NITS;
    }
    return 1.0;
}

fn space_to_nits(c: f32, space: u32) -> f32 {
    if (space == 1u) {
        return pq_to_nits(c);
    }
    if (space == 2u) {
        return hlg_to_nits(c);
    }
    if (space == 3u) {
        return di_to_nits(c);
    }
    return clamp(c, 0.0, 1.0);
}

fn nits_to_space(nits: f32, space: u32) -> f32 {
    if (space == 1u) {
        return nits_to_pq(nits);
    }
    if (space == 2u) {
        return nits_to_hlg(nits);
    }
    if (space == 3u) {
        return nits_to_di(nits);
    }
    return clamp(nits, 0.0, 1.0);
}

fn model_to_nits(u: f32, space: u32) -> f32 {
    if (space == 0u) {
        return clamp(u, 0.0, 1.0);
    }
    return nits_from_sdr(u, space_peak(space));
}

fn to_model(c: f32, space: u32) -> f32 {
    if (space == 0u) {
        return clamp(c, 0.0, 1.0);
    }
    return sdr_from_nits(space_to_nits(c, space), space_peak(space));
}

fn from_model(u: f32, space: u32) -> f32 {
    if (space == 0u) {
        return clamp(u, 0.0, 1.0);
    }
    return nits_to_space(model_to_nits(u, space), space);
}

fn space_to_nits3(v: vec3<f32>, space: u32) -> vec3<f32> {
    return vec3<f32>(
        space_to_nits(v.x, space),
        space_to_nits(v.y, space),
        space_to_nits(v.z, space),
    );
}

fn nits_to_space3(v: vec3<f32>, space: u32) -> vec3<f32> {
    return vec3<f32>(
        nits_to_space(v.x, space),
        nits_to_space(v.y, space),
        nits_to_space(v.z, space),
    );
}

fn to_model3(v: vec3<f32>, space: u32) -> vec3<f32> {
    return vec3<f32>(
        to_model(v.x, space),
        to_model(v.y, space),
        to_model(v.z, space),
    );
}

fn model_to_nits3(v: vec3<f32>, space: u32) -> vec3<f32> {
    return vec3<f32>(
        model_to_nits(v.x, space),
        model_to_nits(v.y, space),
        model_to_nits(v.z, space),
    );
}
