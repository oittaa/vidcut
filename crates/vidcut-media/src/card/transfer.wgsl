fn hlg_scene(c: vec3<f32>) -> vec3<f32> {
    let high = (exp((c - vec3<f32>(0.55991073)) / 0.17883277) + vec3<f32>(0.28466892)) / 12.0;
    return select(high, c * abs(c) / 3.0, c <= vec3<f32>(0.5));
}

fn hlg_signal(l: vec3<f32>) -> vec3<f32> {
    let high = 0.17883277 * log(max(12.0 * l - vec3<f32>(0.28466892), vec3<f32>(1e-30))) + vec3<f32>(0.55991073);
    return select(high, sign(l) * sqrt(3.0 * abs(l)), l <= vec3<f32>(1.0 / 12.0));
}

fn di_decode(c: vec3<f32>) -> vec3<f32> {
    let lin = c / 10.44426855;
    let log_part = pow(vec3<f32>(2.0), c / 0.07329248 - vec3<f32>(7.0)) - vec3<f32>(0.0075);
    return select(lin, log_part, c > vec3<f32>(0.02740668));
}

fn di_encode(l: vec3<f32>) -> vec3<f32> {
    let lin = l * 10.44426855;
    let log_part = (log2(max(l + vec3<f32>(0.0075), vec3<f32>(1e-30))) + vec3<f32>(7.0)) * 0.07329248;
    return select(lin, log_part, l > vec3<f32>(0.00262409));
}

fn signed_pow3(c: vec3<f32>, g: f32) -> vec3<f32> {
    let a = abs(c);
    return select(vec3<f32>(0.0), sign(c) * pow(max(a, vec3<f32>(1e-30)), vec3<f32>(g)), a > vec3<f32>(0.0));
}

fn decode(c_in: vec3<f32>, transfer: u32, scale: f32) -> vec3<f32> {
    if transfer == 0u || transfer == 5u {
        return signed_pow3(c_in, 2.4) * scale;
    }
    if transfer == 4u {
        return signed_pow3(c_in, 2.6) * scale;
    }
    if transfer == 3u {
        return di_decode(c_in) * scale;
    }
    var c = max(c_in, vec3<f32>(0.0));
    if transfer == 1u {
        let e = pow(c, vec3<f32>(1.0 / 78.84375));
        let num = max(e - vec3<f32>(0.8359375), vec3<f32>(0.0));
        let den = max(vec3<f32>(18.8515625) - 18.6875 * e, vec3<f32>(1.17549435e-38));
        c = pow(num / den, vec3<f32>(1.0 / 0.1593017578125));
    } else {
        c = pow(hlg_scene(c), vec3<f32>(1.2));
    }
    return c * scale;
}
