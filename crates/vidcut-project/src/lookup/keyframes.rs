use crate::model::{Handle, KeyParam, KeySkew};

pub fn takes_shape(param: KeyParam) -> bool {
    !matches!(
        param.on_line().0,
        KeyParam::Anchor | KeyParam::TextPosition | KeyParam::Speed | KeyParam::RetimeFrame
    )
}

pub fn skew_point(skew: &KeySkew, t: f64, val: f64) -> [f64; 2] {
    let tw = skew.from_t[1] - skew.from_t[0];
    let vh = skew.from_v[1] - skew.from_v[0];
    let u = (t - skew.from_t[0]) / tw;
    let v = (val - skew.from_v[0]) / vh;
    let [tl, tr, bl, br] = skew.corners;
    let w_tl = (1.0 - u) * v;
    let w_tr = u * v;
    let w_bl = (1.0 - u) * (1.0 - v);
    let w_br = u * (1.0 - v);
    [
        w_tl * tl[0] + w_tr * tr[0] + w_bl * bl[0] + w_br * br[0],
        w_tl * tl[1] + w_tr * tr[1] + w_bl * bl[1] + w_br * br[1],
    ]
}

pub fn skew_handle(
    skew: &KeySkew,
    t: f64,
    val: f64,
    h: Handle,
    out: bool,
    keep_value: bool,
) -> Handle {
    let tw = skew.from_t[1] - skew.from_t[0];
    let vh = skew.from_v[1] - skew.from_v[0];
    let u = (t - skew.from_t[0]) / tw;
    let v = (val - skew.from_v[0]) / vh;
    let [tl, tr, bl, br] = skew.corners;
    let dpt_du = v * (tr[0] - tl[0]) + (1.0 - v) * (br[0] - bl[0]);
    let dpv_du = v * (tr[1] - tl[1]) + (1.0 - v) * (br[1] - bl[1]);
    let dpt_dv = (1.0 - u) * (tl[0] - bl[0]) + u * (tr[0] - br[0]);
    let dpv_dv = (1.0 - u) * (tl[1] - bl[1]) + u * (tr[1] - br[1]);
    let du = h.frames / tw;
    let dv = h.value / vh;
    let frames = dpt_du * du + dpt_dv * dv;
    Handle {
        frames: if out {
            frames.max(0.0)
        } else {
            frames.min(0.0)
        },
        value: if keep_value {
            h.value
        } else {
            dpv_du * du + dpv_dv * dv
        },
    }
}
