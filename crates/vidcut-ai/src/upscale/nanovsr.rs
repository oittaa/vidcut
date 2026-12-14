use std::cell::RefCell;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use vidcut_project::lru::Lru;
use vidcut_project::model::Upscaler;

use crate::models::{self, Fetch, Need};
use vidcut_media::card::held::Held;
use vidcut_media::compute::{self, bytes, group, halves, words};
use vidcut_media::error::{Error, Result};
use vidcut_project::catalog::{self, NANOVSR_WEIGHTS as WEIGHTS};

pub const SCALE: u32 = catalog::NANOVSR_SCALE;
pub const FRAMES: usize = catalog::NANOVSR_FRAMES;
const FEATURES: usize = 96;
const BLOCKS: usize = 30;
const PADDED: usize = 8;
const RGB: usize = vidcut_media::card::held::RGBAF32;
const EPS: f32 = 1e-5;
const LEAK: f32 = 0.1;
const TILE: usize = 256;
const MARGIN: usize = 4;
const BLOCK: usize = 16;
const OUT_BLOCK: usize = 64;
const SHARED: u32 = ((8 * 18 * 18 + 8 * 9 * OUT_BLOCK) * 4) as u32;
const CONV3X3_COOP16_SHARED: u32 = 31_296;
const CONV3X3_COOP8_SHARED: u32 = 9_152;
const FUSION_COOP16_SHARED: u32 = 25_088;
const FUSION_COOP8_SHARED: u32 = 8_448;

pub fn needed(dir: &Path) -> Vec<Need> {
    [WEIGHTS]
        .iter()
        .filter(|f| !models::present(dir, f))
        .map(|f| Need {
            title: f.title.into(),
            bytes: Some(f.bytes),
            system: false,
        })
        .collect()
}

pub fn get_ready(dir: &Path, download: bool) -> Result<()> {
    if models::present(dir, &WEIGHTS) {
        return Ok(());
    }
    if !download {
        return Err(Error::Missing(format!(
            "{} isn't on this computer yet: pass download (--download) to download it into {}, \
             checked against its SHA-256",
            models::listed(&needed(dir)),
            dir.display()
        )));
    }
    models::network();
    models::fetch(&Fetch::of(&WEIGHTS), dir)?;
    Ok(())
}

pub fn check(sizes: &[(u32, u32)], dir: &Path, download: bool) -> Result<()> {
    get_ready(dir, download)?;
    with_engine(|e| {
        for &size in sizes {
            e.check_size(size)?;
        }
        Ok(())
    })
}

#[derive(Clone)]
struct Conv {
    cin: usize,
    cout: usize,
    pub weights: Vec<f32>,
    pub bias: Vec<f32>,
}

struct Net {
    extract: Conv,
    forward: Vec<Conv>,
    backward: Vec<Conv>,
    fusion: Conv,
    up1: Conv,
    up1_alpha: f32,
    up2: Conv,
    up2_alpha: f32,
    last: Conv,
}

struct Tensors {
    path: std::path::PathBuf,
    it: std::vec::IntoIter<Vec<u8>>,
}

impl Tensors {
    fn open(path: &Path) -> Result<Self> {
        let bad = |e: String| Error::Invalid(format!("{}: {e}", path.display()));
        let file = std::fs::File::open(path)?;
        let mut zip = zip::ZipArchive::new(file).map_err(|e| bad(e.to_string()))?;
        let prefix = zip
            .file_names()
            .filter_map(|n| n.ok())
            .find_map(|n| n.strip_suffix("data.pkl").map(str::to_string))
            .ok_or_else(|| bad("no data.pkl".into()))?;
        let mut all = Vec::new();
        while let Ok(mut entry) = zip.by_name(&format!("{prefix}data/{}", all.len())) {
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            all.push(bytes);
        }
        Ok(Self {
            path: path.to_path_buf(),
            it: all.into_iter(),
        })
    }

    fn bad(&self) -> Error {
        Error::Invalid(format!(
            "{}: not the weights of NanoVSR 5.4M",
            self.path.display()
        ))
    }

    fn floats(&mut self, n: usize) -> Result<Vec<f32>> {
        match self.it.next() {
            Some(b) if b.len() == n * 4 => Ok(b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| f32::from_le_bytes(*v))
                .collect()),
            _ => Err(self.bad()),
        }
    }

    fn count(&mut self) -> Result<()> {
        match self.it.next() {
            Some(b) if b.len() == 8 => Ok(()),
            _ => Err(self.bad()),
        }
    }

    fn norm(&mut self, c: usize) -> Result<(Vec<f32>, Vec<f32>)> {
        let gamma = self.floats(c)?;
        let beta = self.floats(c)?;
        let mean = self.floats(c)?;
        let var = self.floats(c)?;
        self.count()?;
        let scale: Vec<f32> = gamma
            .iter()
            .zip(&var)
            .map(|(g, v)| g / (v + EPS).sqrt())
            .collect();
        let shift = beta
            .iter()
            .zip(&mean)
            .zip(&scale)
            .map(|((b, m), s)| b - m * s)
            .collect();
        Ok((scale, shift))
    }

    fn block(&mut self, cin: usize, cout: usize) -> Result<Conv> {
        let identity = (cin == cout).then(|| self.norm(cin)).transpose()?;
        let dense = self.floats(cout * cin * 9)?;
        let (s3, b3) = self.norm(cout)?;
        let one = self.floats(cout * cin)?;
        let (s1, b1) = self.norm(cout)?;
        let mut weights = vec![0f32; cout * cin * 9];
        let mut bias = vec![0f32; cout];
        for co in 0..cout {
            for ci in 0..cin {
                for k in 0..9 {
                    weights[(co * cin + ci) * 9 + k] = dense[(co * cin + ci) * 9 + k] * s3[co];
                }
                weights[(co * cin + ci) * 9 + 4] += one[co * cin + ci] * s1[co];
            }
            bias[co] = b3[co] + b1[co];
            if let Some((si, bi)) = &identity {
                weights[(co * cin + co) * 9 + 4] += si[co];
                bias[co] += bi[co];
            }
        }
        Ok(Conv {
            cin,
            cout,
            weights,
            bias,
        })
    }

    fn conv(&mut self, cin: usize, cout: usize, size: usize) -> Result<Conv> {
        let weights = self.floats(cout * cin * size * size)?;
        let bias = self.floats(cout)?;
        Ok(Conv {
            cin,
            cout,
            weights,
            bias,
        })
    }

    fn alpha(&mut self) -> Result<f32> {
        Ok(self.floats(1)?[0])
    }
}

pub fn inspect(dir: &Path, download: bool) -> Result<()> {
    get_ready(dir, download)?;
    models::verify(dir, &[WEIGHTS])?;
    read(&dir.join(WEIGHTS.name)).map(drop)
}

fn read(path: &Path) -> Result<Net> {
    let mut t = Tensors::open(path)?;
    let extract = t.block(3, FEATURES)?;
    let forward = (0..BLOCKS)
        .map(|_| t.block(FEATURES, FEATURES))
        .collect::<Result<Vec<_>>>()?;
    let backward = (0..BLOCKS)
        .map(|_| t.block(FEATURES, FEATURES))
        .collect::<Result<Vec<_>>>()?;
    let fusion = t.conv(2 * FEATURES, FEATURES, 1)?;
    let up1 = t.conv(FEATURES, 4 * FEATURES, 3)?;
    let up1_alpha = t.alpha()?;
    let up2 = t.conv(FEATURES, 4 * 32, 3)?;
    let up2_alpha = t.alpha()?;
    let last = t.conv(32, 3, 3)?;
    if t.it.next().is_some() {
        return Err(t.bad());
    }
    Ok(Net {
        extract,
        forward,
        backward,
        fusion,
        up1,
        up1_alpha,
        up2,
        up2_alpha,
        last,
    })
}

#[derive(Clone, Copy, PartialEq)]
struct Shape {
    cin: usize,
    cout: usize,
    size: usize,
    act: bool,
    join: bool,
    wino: bool,
    sum: bool,
    shuffle: bool,
}

impl Shape {
    fn new(cin: usize, cout: usize, size: usize, act: bool, join: bool, sum: bool) -> Self {
        let wino = size == 3 && cin == FEATURES;
        Self {
            cin,
            cout,
            size,
            act,
            join,
            wino,
            sum,
            shuffle: wino && cout != cin,
        }
    }
}

fn laid_out(c: &Conv, size: usize) -> (usize, usize, Vec<f32>, Vec<f32>) {
    let taps = size * size;
    let cin = c.cin.next_multiple_of(PADDED);
    let cout = c.cout.next_multiple_of(BLOCK);
    let mut weights = vec![0f32; cin * taps * cout];
    for co in 0..c.cout {
        for ci in 0..c.cin {
            for k in 0..taps {
                weights[(ci * taps + k) * cout + co] = c.weights[(co * c.cin + ci) * taps + k];
            }
        }
    }
    let mut bias = c.bias.clone();
    bias.resize(cout, 0.0);
    (cin, cout, weights, bias)
}

fn conv_shader(s: Shape) -> String {
    let Shape {
        cin,
        cout,
        size,
        act,
        join,
        ..
    } = s;
    let taps = size * size;
    let mut body = String::new();
    for ky in 0..size {
        body += &format!(
            "            {{\n            let row = ci * HALO * HALO + (py + {ky}u) * HALO + px;\n"
        );
        for j in 0..3 + size {
            body += &format!("            let i{j} = tile[row + {j}u];\n");
        }
        for kx in 0..size {
            body += &format!(
                "            {{\n            let wb = (ci * TAPS + {k}u) * 16u + g * 4u;\n",
                k = ky * size + kx
            );
            for q in 0..4 {
                body += &format!("            let w{q} = wts[wb + {q}u];\n");
            }
            for j in 0..4 {
                for q in 0..4 {
                    body += &format!(
                        "            a{j}{q} = fma(vec4<f32>(i{i}), w{q}, a{j}{q});\n",
                        i = j + kx
                    );
                }
            }
            body += "            }\n";
        }
        body += "            }\n";
    }
    let mut decl = String::new();
    for j in 0..4 {
        for q in 0..4 {
            decl += &format!("    var a{j}{q} = vec4<f32>(0.0);\n");
        }
    }
    let mut write = String::new();
    for j in 0..4 {
        write += &format!(
            "    if (x0 + px + {j}u < size.w && y0 + py < size.h) {{\n        let o = ((y0 + py) * size.w + x0 + px + {j}u) * (COUT / 2u) + (base + g * 16u) / 2u;\n"
        );
        for q in 0..4 {
            write += &format!(
                "        {{\n        let co = base + g * 16u + {q}u * 4u;\n        var v = a{j}{q} + vec4<f32>(bias[co], bias[co + 1u], bias[co + 2u], bias[co + 3u]);\n"
            );
            if act {
                write += "        let al = vec4<f32>(alpha[co], alpha[co + 1u], alpha[co + 2u], alpha[co + 3u]);\n        v = select(v * al, v, v >= vec4<f32>(0.0));\n";
            }
            write += &format!(
                "        dst[o + {a}u] = pack2x16float(v.xy);\n        dst[o + {b}u] = pack2x16float(v.zw);\n        }}\n",
                a = q * 2,
                b = q * 2 + 1
            );
        }
        write += "    }\n";
    }
    let fetch = if join {
        "@group(0) @binding(6) var<storage, read> src2: array<u32>;

fn fetch(p: u32, c: u32) -> u32 {
    if (c < CIN / 2u) {
        return src[p * (CIN / 4u) + c / 2u];
    }
    return src2[p * (CIN / 4u) + (c - CIN / 2u) / 2u];
}"
    } else {
        "fn fetch(p: u32, c: u32) -> u32 {
    return src[p * (CIN / 2u) + c / 2u];
}"
    };
    let halo = 15 + size;
    let pad = size / 2;
    let tile = 8 * halo * halo;
    let wts = 8 * taps * 16;
    format!(
        r#"
const CIN: u32 = {cin}u;
const COUT: u32 = {cout}u;
const TILE: u32 = 16u;
const HALO: u32 = {halo}u;
const PAD: i32 = {pad};
const TAPS: u32 = {taps}u;
const CHUNK: u32 = 8u;

struct Size {{ w: u32, h: u32 }}
@group(0) @binding(0) var<uniform> size: Size;
@group(0) @binding(1) var<storage, read> src: array<u32>;
@group(0) @binding(2) var<storage, read> weights: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read> alpha: array<f32>;
@group(0) @binding(5) var<storage, read_write> dst: array<u32>;
{fetch}

var<workgroup> tile: array<f32, {tile}>;
var<workgroup> wts: array<vec4<f32>, {wts}>;

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let g = li / 64u;
    let p = li % 64u;
    let px = (p % 4u) * 4u;
    let py = p / 4u;
    let x0 = wg.x * TILE;
    let y0 = wg.y * TILE;
    let base = wg.z * 64u;
    let groups = min(4u, (COUT - base) / 16u);
    let quads = groups * 4u;
{decl}
    for (var c0 = 0u; c0 < CIN; c0 += CHUNK) {{
        for (var i = li; i < HALO * HALO * (CHUNK / 2u); i += 256u) {{
            let pair = i / (HALO * HALO);
            let pos = i % (HALO * HALO);
            let gx = i32(x0 + pos % HALO) - PAD;
            let gy = i32(y0 + pos / HALO) - PAD;
            var v = vec2<f32>(0.0);
            if (gx >= 0 && gy >= 0 && gx < i32(size.w) && gy < i32(size.h)) {{
                v = unpack2x16float(fetch(u32(gy) * size.w + u32(gx), c0 + pair * 2u));
            }}
            tile[(pair * 2u) * HALO * HALO + pos] = v.x;
            tile[(pair * 2u + 1u) * HALO * HALO + pos] = v.y;
        }}
        for (var i = li; i < CHUNK * TAPS * 16u; i += 256u) {{
            let ck = i / 16u;
            let q = i % 16u;
            if (q < quads) {{
                wts[i] = weights[(c0 * TAPS + ck) * (COUT / 4u) + base / 4u + q];
            }}
        }}
        workgroupBarrier();
        if (g < groups) {{
            for (var ci = 0u; ci < CHUNK; ci++) {{
{body}
            }}
        }}
        workgroupBarrier();
    }}
    _ = alpha[0];
    if (g >= groups) {{
        return;
    }}
{write}
}}
"#
    )
}

fn winograd(c: &Conv) -> Vec<f32> {
    let mut u = vec![0f32; c.cin * 16 * c.cout];
    for co in 0..c.cout {
        for ci in 0..c.cin {
            let g = |a: usize, b: usize| f64::from(c.weights[(co * c.cin + ci) * 9 + a * 3 + b]);
            let rows = [0, 1, 2].map(|b| {
                [
                    g(0, b),
                    (g(0, b) + g(1, b) + g(2, b)) / 2.0,
                    (g(0, b) - g(1, b) + g(2, b)) / 2.0,
                    g(2, b),
                ]
            });
            for r in 0..4 {
                let h = [rows[0][r], rows[1][r], rows[2][r]];
                let v = [
                    h[0],
                    (h[0] + h[1] + h[2]) / 2.0,
                    (h[0] - h[1] + h[2]) / 2.0,
                    h[2],
                ];
                for (k, v) in v.iter().enumerate() {
                    u[(ci * 16 + r * 4 + k) * c.cout + co] = *v as f32;
                }
            }
        }
    }
    u
}

fn conv3x3_coop_weights(c: &Conv) -> Vec<f32> {
    let mut w = vec![0f32; 9 * c.cin * c.cout];
    for co in 0..c.cout {
        for ci in 0..c.cin {
            for tap in 0..9 {
                w[(tap * c.cin + ci) * c.cout + co] = c.weights[(co * c.cin + ci) * 9 + tap];
            }
        }
    }
    w
}

fn conv3x3_coop_bn(tile: u32, cout: usize) -> u32 {
    if tile == 16 {
        if cout == FEATURES { 96 } else { 128 }
    } else if cout == FEATURES {
        48
    } else {
        64
    }
}

fn conv3x3_coop_shader(tile: u32, cout: usize, act: bool, sum: bool, shuffle: bool) -> String {
    let raw_w = tile + 2;
    let raw_h = 10u32;
    let ck = 2 * tile;
    let bn = conv3x3_coop_bn(tile, cout);
    let str_a = ck + 8;
    let str_b = bn + 8;
    let sa_elems = raw_w * raw_h * str_a;
    let sb_elems = ck * str_b;
    let sc_elems = 8 * tile * tile;
    let a_cols4 = ck / 4;
    let a_total = raw_w * raw_h * a_cols4;
    let b_cols4 = bn / 4;
    let b_total = ck * b_cols4;
    let b_loads = b_total.div_ceil(256);
    let n_tiles = bn / (2 * tile);
    let tile_sq = tile * tile;
    let q_lim = tile_sq / 4;
    let g_lim = tile_sq / 8;
    let mat = format!("coop_mat{tile}x{tile}");
    let fetch = if sum {
        "@group(0) @binding(6) var<storage, read> src2: array<vec4<f16>>;\n\n\
         fn fetch4(i: u32) -> vec4<f16> {\n    return vec4<f16>(vec4<f32>(src[i]) + vec4<f32>(src2[i]));\n}"
    } else {
        "fn fetch4(i: u32) -> vec4<f16> {\n    return src[i];\n}"
    };
    let activate = if act {
        "v = select(v * vec4<f32>(alpha[co], alpha[co + 1u], alpha[co + 2u], alpha[co + 3u]), v, v >= vec4<f32>(0.0));"
    } else {
        "_ = alpha[0];"
    };
    let mut decl_c = String::new();
    for tm in 0..2u32 {
        for tn in 0..n_tiles {
            decl_c += &format!("    var c{tm}{tn} = {mat}<f32, C>();\n");
        }
    }
    let mut decl_b = String::new();
    let mut init_b = String::new();
    let mut store_b = String::new();
    let mut fetch_b = String::new();
    for j in 0..b_loads {
        let off = j * 256;
        let guarded = (j + 1) * 256 > b_total;
        let (open, close) = if guarded {
            (format!("if (be{j} < {b_total}u) {{\n"), "}\n")
        } else {
            (String::new(), "")
        };
        decl_b += &format!(
            "    let be{j} = li + {off}u;\n\
             let br{j} = be{j} / {b_cols4}u;\n\
             let bc{j} = be{j} % {b_cols4}u;\n\
             var pb{j} = vec4<f16>(0.0h);\n"
        );
        init_b += &format!(
            "        {open}        pb{j} = weights[(c0 + br{j}) * (COUT / 4u) + n0 / 4u + bc{j}];\n\
             {close}"
        );
        store_b += &format!(
            "            {open}            let bat{j} = br{j} * STR_B + bc{j} * 4u;\n\
             sb[bat{j}] = pb{j}.x; sb[bat{j} + 1u] = pb{j}.y; sb[bat{j} + 2u] = pb{j}.z; sb[bat{j} + 3u] = pb{j}.w;\n\
             {close}"
        );
        fetch_b += &format!(
            "                {open}                pb{j} = weights[(nt * 96u + c0 + br{j}) * (COUT / 4u) + n0 / 4u + bc{j}];\n\
             {close}"
        );
    }
    let mut mma_step = String::new();
    for ks in [0u32, tile] {
        mma_step += &format!(
            "            {{\n\
             let a0 = coopLoadT<{mat}<f16, A>>(&sa[((sg_m * 2u + ky) * {raw_w}u + kx) * STR_A + {ks}u], STR_A);\n\
             let a1 = coopLoadT<{mat}<f16, A>>(&sa[((sg_m * 2u + 1u + ky) * {raw_w}u + kx) * STR_A + {ks}u], STR_A);\n"
        );
        for tn in 0..n_tiles {
            mma_step += &format!(
                "            let b{tn} = coopLoadT<{mat}<f16, B>>(&sb[{ks}u * STR_B + (sg_n * {n_tiles}u + {tn}u) * TILE], STR_B);\n\
                 c0{tn} = coopMultiplyAdd(a0, b{tn}, c0{tn});\n\
                 c1{tn} = coopMultiplyAdd(a1, b{tn}, c1{tn});\n"
            );
        }
        mma_step += "            }\n";
    }
    let mut epilogue = String::new();
    for tm in 0..2u32 {
        for tn in 0..n_tiles {
            let tail = if tm == 1 && tn + 1 == n_tiles {
                ""
            } else {
                "    workgroupBarrier();\n"
            };
            if shuffle {
                epilogue += &format!(
                    r#"    coopStoreT(c{tm}{tn}, &sc[sg * {tile_sq}u], {tile}u);
    workgroupBarrier();
    if (lane < {g_lim}u) {{
        let off = lane * 8u;
        let px = x0 + off / {tile}u;
        let py = y0 + sg_m * 2u + {tm}u;
        let co = n0 + (sg_n * {n_tiles}u + {tn}u) * {tile}u + off % {tile}u;
        let sb_i = sg * {tile_sq}u + off;
        let y0v = vec4<f32>(sc[sb_i], sc[sb_i + 1u], sc[sb_i + 2u], sc[sb_i + 3u]);
        let y1v = vec4<f32>(sc[sb_i + 4u], sc[sb_i + 5u], sc[sb_i + 6u], sc[sb_i + 7u]);
        place(px, py, co, y0v, y1v);
    }}
{tail}"#
                );
            } else {
                epilogue += &format!(
                    r#"    coopStoreT(c{tm}{tn}, &sc[sg * {tile_sq}u], {tile}u);
    workgroupBarrier();
    for (var q = lane; q < {q_lim}u; q += 32u) {{
        let off = q * 4u;
        let px = x0 + off / {tile}u;
        let py = y0 + sg_m * 2u + {tm}u;
        let co = n0 + (sg_n * {n_tiles}u + {tn}u) * {tile}u + off % {tile}u;
        let sb_i = sg * {tile_sq}u + off;
        put(px, py, co, vec4<f32>(sc[sb_i], sc[sb_i + 1u], sc[sb_i + 2u], sc[sb_i + 3u]));
    }}
{tail}"#
                );
            }
        }
    }
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;

const TILE: u32 = {tile}u;
const CK: u32 = {ck}u;
const BN: u32 = {bn}u;
const COUT: u32 = {cout}u;
const STR_A: u32 = {str_a}u;
const STR_B: u32 = {str_b}u;

struct Size {{ w: u32, h: u32, sw: u32, ox: u32, oy: u32, p0: u32, p1: u32, p2: u32 }}
@group(0) @binding(0) var<uniform> size: Size;
@group(0) @binding(1) var<storage, read> src: array<vec4<f16>>;
@group(0) @binding(2) var<storage, read> weights: array<vec4<f16>>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read> alpha: array<f32>;
@group(0) @binding(5) var<storage, read_write> dst: array<u32>;
{fetch}

var<workgroup> sa: array<f16, {sa_elems}>;
var<workgroup> sb: array<f16, {sb_elems}>;
var<workgroup> sc: array<f32, {sc_elems}>;

fn act4(y: vec4<f32>, co: u32) -> vec4<f32> {{
    var v = y + vec4<f32>(bias[co], bias[co + 1u], bias[co + 2u], bias[co + 3u]);
    {activate}
    return v;
}}

fn put(px: u32, py: u32, co: u32, y: vec4<f32>) {{
    if (px < size.w && py < size.h) {{
        let v = act4(y, co);
        let o = (py * size.w + px) * (COUT / 2u) + co / 2u;
        dst[o] = pack2x16float(v.xy);
        dst[o + 1u] = pack2x16float(v.zw);
    }}
}}

fn place(px: u32, py: u32, co: u32, y0: vec4<f32>, y1: vec4<f32>) {{
    if (px < size.w && py < size.h) {{
        let a = act4(y0, co);
        let b = act4(y1, co + 4u);
        let ow = size.w * 2u;
        let o = (py * 2u * ow + px * 2u) * (COUT / 8u) + co / 8u;
        dst[o] = pack2x16float(vec2<f32>(a.x, b.x));
        dst[o + COUT / 8u] = pack2x16float(vec2<f32>(a.y, b.y));
        dst[o + ow * (COUT / 8u)] = pack2x16float(vec2<f32>(a.z, b.z));
        dst[o + (ow + 1u) * (COUT / 8u)] = pack2x16float(vec2<f32>(a.w, b.w));
    }}
}}

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    let n0 = wg.x * BN;
    let x0 = wg.y * TILE;
    let y0 = wg.z * 8u;
    let sg_m = sg / 2u;
    let sg_n = sg % 2u;
{decl_c}{decl_b}    for (var c0 = 0u; c0 < 96u; c0 += CK) {{
        for (var e = li; e < {a_total}u; e += 256u) {{
            let px_i = e / {a_cols4}u;
            let cg = e % {a_cols4}u;
            let rx = i32(x0 + px_i % {raw_w}u) - 1;
            let ry = i32(y0 + px_i / {raw_w}u) - 1;
            var v = vec4<f16>(0.0h);
            if (rx >= 0 && ry >= 0 && rx < i32(size.w) && ry < i32(size.h)) {{
                let p_at = ((u32(ry) + size.oy) * size.sw + u32(rx) + size.ox) * 24u + c0 / 4u + cg;
                v = fetch4(p_at);
            }}
            let at = px_i * STR_A + cg * 4u;
            sa[at] = v.x; sa[at + 1u] = v.y; sa[at + 2u] = v.z; sa[at + 3u] = v.w;
        }}
{init_b}        for (var tap = 0u; tap < 9u; tap++) {{
{store_b}            workgroupBarrier();
            if (tap + 1u < 9u) {{
                let nt = tap + 1u;
{fetch_b}            }}
            let ky = tap / 3u;
            let kx = tap % 3u;
{mma_step}            workgroupBarrier();
        }}
    }}
{epilogue}}}
"#
    )
}

fn fusion_coop_shader(tile: u32) -> String {
    let bm = 8 * tile;
    let bk = 2 * tile;
    let sa_stride = bk + 8;
    let sb_stride = 96 + 8;
    let sa_elems = bm * sa_stride;
    let sb_elems = bk * sb_stride;
    let sc_elems = 8 * tile * tile;
    let gk = bk / 4;
    let a_loads = (bm * gk) / 256;
    let b_total = bk * 24;
    let n_tiles = 48 / tile;
    let tile_sq = tile * tile;
    let q_lim = tile_sq / 4;
    let mat = format!("coop_mat{tile}x{tile}");
    let mut decl_c = String::new();
    for tm in 0..2u32 {
        for tn in 0..n_tiles {
            decl_c += &format!("    var c{tm}{tn} = {mat}<f32, C>();\n");
        }
    }
    let mut load_a = String::new();
    for j in 0..a_loads {
        let off = j * 256;
        load_a += &format!(
            "        {{\n\
             let ae = li + {off}u;\n\
             let ar = ae / {gk}u;\n\
             let cg = ae % {gk}u;\n\
             var v = vec4<f16>(0.0h);\n\
             if (m0 + ar < m_all) {{\n\
                 if (k0 < 96u) {{\n\
                     v = src[(m0 + ar) * 24u + k0 / 4u + cg];\n\
                 }} else {{\n\
                     v = src2[(m0 + ar) * 24u + (k0 - 96u) / 4u + cg];\n\
                 }}\n\
             }}\n\
             let at = ar * SA_STRIDE + cg * 4u;\n\
             sa[at] = v.x; sa[at + 1u] = v.y; sa[at + 2u] = v.z; sa[at + 3u] = v.w;\n\
             }}\n"
        );
    }
    let mut k_step = String::new();
    for ks in [0u32, tile] {
        k_step += &format!(
            "        {{\n\
             let a0 = coopLoadT<{mat}<f16, A>>(&sa[(sg_m * 2u * TILE) * SA_STRIDE + {ks}u], SA_STRIDE);\n\
             let a1 = coopLoadT<{mat}<f16, A>>(&sa[((sg_m * 2u + 1u) * TILE) * SA_STRIDE + {ks}u], SA_STRIDE);\n"
        );
        for tn in 0..n_tiles {
            k_step += &format!(
                "        let b{tn} = coopLoadT<{mat}<f16, B>>(&sb[{ks}u * SB_STRIDE + (sg_n * {n_tiles}u + {tn}u) * TILE], SB_STRIDE);\n\
                 c0{tn} = coopMultiplyAdd(a0, b{tn}, c0{tn});\n\
                 c1{tn} = coopMultiplyAdd(a1, b{tn}, c1{tn});\n"
            );
        }
        k_step += "        }\n";
    }
    let mut epilogue = String::new();
    for tm in 0..2u32 {
        for tn in 0..n_tiles {
            epilogue += &format!(
                r#"    coopStoreT(c{tm}{tn}, &sc[sg * {tile_sq}u], {tile}u);
    workgroupBarrier();
    for (var q = lane; q < {q_lim}u; q += 32u) {{
        let off = q * 4u;
        let rr = off / {tile}u;
        let cc = off % {tile}u;
        let m = m0 + (sg_m * 2u + {tm}u) * {tile}u + rr;
        let co = (sg_n * {n_tiles}u + {tn}u) * {tile}u + cc;
        if (m < m_all) {{
            let sb_i = sg * {tile_sq}u + off;
            let v = vec4<f32>(sc[sb_i], sc[sb_i + 1u], sc[sb_i + 2u], sc[sb_i + 3u])
                + vec4<f32>(bias[co], bias[co + 1u], bias[co + 2u], bias[co + 3u]);
            let o = m * 48u + co / 2u;
            dst[o] = pack2x16float(v.xy);
            dst[o + 1u] = pack2x16float(v.zw);
        }}
    }}
    workgroupBarrier();
"#
            );
        }
    }
    format!(
        r#"enable f16;
enable wgpu_cooperative_matrix;

const TILE: u32 = {tile}u;
const BM: u32 = {bm}u;
const BK: u32 = {bk}u;
const SA_STRIDE: u32 = {sa_stride}u;
const SB_STRIDE: u32 = {sb_stride}u;

struct Size {{ w: u32, h: u32 }}
@group(0) @binding(0) var<uniform> size: Size;
@group(0) @binding(1) var<storage, read> src: array<vec4<f16>>;
@group(0) @binding(2) var<storage, read> weights: array<vec4<f16>>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read> alpha: array<f32>;
@group(0) @binding(5) var<storage, read_write> dst: array<u32>;
@group(0) @binding(6) var<storage, read> src2: array<vec4<f16>>;

var<workgroup> sa: array<f16, {sa_elems}>;
var<workgroup> sb: array<f16, {sb_elems}>;
var<workgroup> sc: array<f32, {sc_elems}>;

@compute @workgroup_size(256)
fn main(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nwg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
    @builtin(subgroup_id) sg: u32,
    @builtin(subgroup_invocation_id) lane: u32,
) {{
    _ = alpha[0];
    let m_all = size.w * size.h;
    let g = wg.x + wg.y * nwg.x;
    if (g < (m_all + BM - 1u) / BM) {{
    let m0 = g * BM;
    let sg_m = sg / 2u;
    let sg_n = sg % 2u;
{decl_c}    for (var k0 = 0u; k0 < 192u; k0 += BK) {{
{load_a}        for (var e = li; e < {b_total}u; e += 256u) {{
            let br = e / 24u;
            let cg = e % 24u;
            let wv = weights[(k0 + br) * 24u + cg];
            let at = br * SB_STRIDE + cg * 4u;
            sb[at] = wv.x; sb[at + 1u] = wv.y; sb[at + 2u] = wv.z; sb[at + 3u] = wv.w;
        }}
        workgroupBarrier();
{k_step}        workgroupBarrier();
    }}
{epilogue}    }}
}}
"#
    )
}

fn wino_shader(cout: usize, act: bool, sum: bool, shuffle: bool) -> String {
    let mut decl = String::new();
    for k in 0..8 {
        for h in 0..2 {
            decl += &format!("    var a{k}{h} = vec4<f32>(0.0);\n");
        }
    }
    let mut body = String::new();
    for ci in 0..8 {
        body += &format!(
            "        {{\n        let vq = sm[({ci}u * 16u + tv) * 4u + a];\n        let uq = sm[512u + ({ci}u * 16u + t) * 4u + b];\n        let v0 = vec4<f32>(unpack2x16float(vq.x), unpack2x16float(vq.y));\n        let v1 = vec4<f32>(unpack2x16float(vq.z), unpack2x16float(vq.w));\n        let u0 = vec4<f32>(unpack2x16float(uq.x), unpack2x16float(uq.y));\n        let u1 = vec4<f32>(unpack2x16float(uq.z), unpack2x16float(uq.w));\n"
        );
        for k in 0..8 {
            let v = format!("v{}.{}", k / 4, ["x", "y", "z", "w"][k % 4]);
            for h in 0..2 {
                body += &format!("        a{k}{h} = fma(vec4<f32>({v}), u{h}, a{k}{h});\n");
            }
        }
        body += "        }\n";
    }
    let mut store = String::new();
    for k in 0..8 {
        let (from, c) = (["va", "vb"][k / 4], ["x", "y", "z", "w"][k % 4]);
        store += &format!(
            "            {{\n            let t = th * 8u + {k}u;\n            sm[(tc * 16u + (t ^ (t >> 3u))) * 4u + tp / 4u][tp % 4u] = pack2x16float(vec2<f32>({from}0.{c}, {from}1.{c}));\n            }}\n"
        );
    }
    let mut epilogue = String::new();
    for r in 0..4 {
        for kk in 0..2 {
            for h in 0..2 {
                epilogue += &format!(
                    "    sm[(t * 8u + a * 2u + {kk}u) * 8u + ((b * 2u + {h}u) ^ (a & 1u))] = bitcast<vec4<u32>>(a{k}{h});\n",
                    k = 2 * r + kk
                );
            }
        }
        let nine = |n: &str| {
            (0..9)
                .map(|i| format!("{n}{r}_{i}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if shuffle {
            epilogue += "    workgroupBarrier();\n    if (li < 128u) {\n";
            for (n, quad) in [("a", 0), ("b", 1)] {
                for i in 0..3 {
                    for k in 0..3 {
                        epilogue += &format!(
                            "        let {n}{r}_{} = bitcast<vec4<f32>>(sm[(((p + {i}u) * 4u + sq + {k}u) * 8u + ej) * 8u + ((2u * qp + {quad}u) ^ ((ej / 2u) & 1u))]);\n",
                            i * 3 + k
                        );
                    }
                }
            }
            epilogue += &format!(
                "        place(x0 + ({}u + ej % 2u) * 2u + sq, y0 + (ej / 2u) * 2u + p, base + qp * 8u, spixel(array<vec4<f32>, 9>({}), p, sq), spixel(array<vec4<f32>, 9>({}), p, sq));\n",
                r * 2,
                nine("a"),
                nine("b")
            );
        } else {
            epilogue += "    workgroupBarrier();\n    {\n";
            for i in 0..3 {
                for k in 0..3 {
                    epilogue += &format!(
                        "        let m{r}_{} = bitcast<vec4<f32>>(sm[(((pp + {i}u) * 4u + qq + {k}u) * 8u + ej) * 8u + (cq ^ ((ej / 2u) & 1u))]);\n",
                        i * 3 + k
                    );
                }
            }
            epilogue += &format!(
                "        put(x0 + ({}u + ej % 2u) * 2u + qq, y0 + (ej / 2u) * 2u + pp, base + cq * 4u, pixel(array<vec4<f32>, 9>({}), pp, qq));\n",
                r * 2,
                nine("m")
            );
        }
        epilogue += "    }\n    workgroupBarrier();\n";
    }
    let activate = if act {
        "v = select(v * vec4<f32>(alpha[co], alpha[co + 1u], alpha[co + 2u], alpha[co + 3u]), v, v >= vec4<f32>(0.0));"
    } else {
        "_ = alpha[0];"
    };
    let fetch = if sum {
        "@group(0) @binding(6) var<storage, read> src2: array<vec4<u32>>;

fn fetch(i: u32) -> array<vec2<f32>, 4> {
    let q = src[i];
    let r = src2[i];
    return array<vec2<f32>, 4>(unpack2x16float(q.x) + unpack2x16float(r.x), unpack2x16float(q.y) + unpack2x16float(r.y), unpack2x16float(q.z) + unpack2x16float(r.z), unpack2x16float(q.w) + unpack2x16float(r.w));
}"
    } else {
        "fn fetch(i: u32) -> array<vec2<f32>, 4> {
    let q = src[i];
    return array<vec2<f32>, 4>(unpack2x16float(q.x), unpack2x16float(q.y), unpack2x16float(q.z), unpack2x16float(q.w));
}"
    };
    format!(
        r#"
const CIN: u32 = {FEATURES}u;
const COUT: u32 = {cout}u;
const CK: u32 = 8u;

struct Size {{ w: u32, h: u32, sw: u32, ox: u32, oy: u32, p0: u32, p1: u32, p2: u32 }}
@group(0) @binding(0) var<uniform> size: Size;
@group(0) @binding(1) var<storage, read> src: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> weights: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> bias: array<f32>;
@group(0) @binding(4) var<storage, read> alpha: array<f32>;
@group(0) @binding(5) var<storage, read_write> dst: array<u32>;
{fetch}

var<workgroup> sm: array<vec4<u32>, 1024>;
var<workgroup> raw: array<vec2<f32>, 960>;

fn act4(y: vec4<f32>, co: u32) -> vec4<f32> {{
    var v = y + vec4<f32>(bias[co], bias[co + 1u], bias[co + 2u], bias[co + 3u]);
    {activate}
    return v;
}}

fn put(px: u32, py: u32, co: u32, y: vec4<f32>) {{
    if (px < size.w && py < size.h) {{
        let v = act4(y, co);
        let o = (py * size.w + px) * (COUT / 2u) + co / 2u;
        dst[o] = pack2x16float(v.xy);
        dst[o + 1u] = pack2x16float(v.zw);
    }}
}}

fn place(px: u32, py: u32, co: u32, y0: vec4<f32>, y1: vec4<f32>) {{
    if (px < size.w && py < size.h) {{
        let a = act4(y0, co);
        let b = act4(y1, co + 4u);
        let ow = size.w * 2u;
        let o = (py * 2u * ow + px * 2u) * (COUT / 8u) + co / 8u;
        dst[o] = pack2x16float(vec2<f32>(a.x, b.x));
        dst[o + COUT / 8u] = pack2x16float(vec2<f32>(a.y, b.y));
        dst[o + ow * (COUT / 8u)] = pack2x16float(vec2<f32>(a.z, b.z));
        dst[o + (ow + 1u) * (COUT / 8u)] = pack2x16float(vec2<f32>(a.w, b.w));
    }}
}}

fn down(a: vec4<f32>, b: vec4<f32>, d: vec4<f32>, p: u32) -> vec4<f32> {{
    return select(a + b + d, a - b - d, p == 1u);
}}

fn pixel(m: array<vec4<f32>, 9>, p: u32, q: u32) -> vec4<f32> {{
    let u0 = down(m[0], m[3], m[6], p);
    let u1 = down(m[1], m[4], m[7], p);
    let u2 = down(m[2], m[5], m[8], p);
    return down(u0, u1, u2, q);
}}

fn spixel(m: array<vec4<f32>, 9>, p: u32, q: u32) -> vec4<f32> {{
    let s = select(1.0, -1.0, p == 1u);
    let u0 = m[0] + s * (m[3] + m[6]);
    let u1 = m[1] + s * (m[4] + m[7]);
    let u2 = m[2] + s * (m[5] + m[8]);
    return down(u0, u1, u2, q);
}}

fn spread(w: vec4<f32>) -> vec4<f32> {{
    return vec4<f32>(w.x - w.z, w.y + w.z, w.z - w.y, w.y - w.w);
}}

fn rows(e0: vec4<f32>, e1: vec4<f32>, e2: vec4<f32>, th: u32) -> array<vec4<f32>, 2> {{
    return array<vec4<f32>, 2>(spread(select(e0 - e2, e1 - e0, th == 1u)), spread(select(e1 + e2, e0 - e2, th == 1u)));
}}

@compute @workgroup_size(256)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {{
    let t = li / 16u;
    let tv = t ^ (t >> 3u);
    let a = (li / 4u) % 4u;
    let b = li % 4u;
    let x0 = wg.y * 16u;
    let y0 = wg.z * 8u;
    let base = wg.x * 32u;
    let rx = i32(x0 + li % 18u) - 1;
    let ry = i32(y0 + li / 18u) - 1;
    let rin = li < 180u && rx >= 0 && ry >= 0 && rx < i32(size.w) && ry < i32(size.h);
    var rsrc = 0u;
    if (rin) {{
        rsrc = ((u32(ry) + size.oy) * size.sw + u32(rx) + size.ox) * (CIN / 8u);
    }}
    let rk = (li / 18u) * 12u + (li % 18u) / 2u;
    let re = li & 1u;
    let tp = li % 16u;
    let th = (li / 16u) % 2u;
    let tc = li / 32u;
    let tb = tc * 120u + ((tp / 4u) * 2u + th) * 12u + (tp % 4u) * 2u;
    let ur = li / 4u;
    let uk = li % 4u;
{decl}
    for (var c0 = 0u; c0 < CIN; c0 += CK) {{
        if (li < 180u) {{
            var pix = array<vec2<f32>, 4>();
            if (rin) {{
                pix = fetch(rsrc + c0 / 8u);
            }}
            raw[rk][re] = pix[0].x;
            raw[120u + rk][re] = pix[0].y;
            raw[240u + rk][re] = pix[1].x;
            raw[360u + rk][re] = pix[1].y;
            raw[480u + rk][re] = pix[2].x;
            raw[600u + rk][re] = pix[2].y;
            raw[720u + rk][re] = pix[3].x;
            raw[840u + rk][re] = pix[3].y;
        }}
        workgroupBarrier();
        {{
            let q00 = raw[tb];
            let q01 = raw[tb + 1u];
            let q02 = raw[tb + 2u];
            let q10 = raw[tb + 12u];
            let q11 = raw[tb + 13u];
            let q12 = raw[tb + 14u];
            let q20 = raw[tb + 24u];
            let q21 = raw[tb + 25u];
            let q22 = raw[tb + 26u];
            let ra = rows(vec4<f32>(q00, q01), vec4<f32>(q10, q11), vec4<f32>(q20, q21), th);
            let rb = rows(vec4<f32>(q01, q02), vec4<f32>(q11, q12), vec4<f32>(q21, q22), th);
            let va0 = ra[0];
            let vb0 = ra[1];
            let va1 = rb[0];
            let vb1 = rb[1];
{store}
        }}
        sm[512u + ur * 4u + uk] = weights[(c0 * 16u + ur) * (COUT / 8u) + base / 8u + uk];
        sm[768u + ur * 4u + uk] = weights[(c0 * 16u + ur + 64u) * (COUT / 8u) + base / 8u + uk];
        workgroupBarrier();
{body}
    }}
    workgroupBarrier();
    let jb = li % 64u;
    let ej = jb / 8u;
    let cq = jb % 8u;
    let qp = (jb / 2u) % 4u;
    let p = jb % 2u;
    let sq = li / 64u;
    let pp = li / 128u;
    let qq = (li / 64u) % 2u;
{epilogue}
}}
"#
    )
}

const PACK: &str = r#"
struct Size { w: u32, h: u32, sw: u32, ox: u32, oy: u32, p0: u32, p1: u32, p2: u32 }
@group(0) @binding(0) var<uniform> size: Size;
@group(0) @binding(1) var<storage, read> rgb: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> dst: array<u32>;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= size.w || id.y >= size.h) {
        return;
    }
    let p = id.y * size.w + id.x;
    let v = clamp(rgb[p].rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    dst[p * 4u] = pack2x16float(v.xy);
    dst[p * 4u + 1u] = pack2x16float(vec2<f32>(v.z, 0.0));
    dst[p * 4u + 2u] = 0u;
    dst[p * 4u + 3u] = 0u;
}
"#;

fn last_shader(use_f16: bool) -> String {
    let mut body = String::new();
    for ky in 0..3 {
        for j in 0..6usize {
            if use_f16 {
                body += &format!(
                    "    {{\n    let y = ly + {ky} - 1;\n    let x = lx + {j} - 1;\n    var q = array<vec4<f16>, 8>(vec4<f16>(0.0h), vec4<f16>(0.0h), vec4<f16>(0.0h), vec4<f16>(0.0h), vec4<f16>(0.0h), vec4<f16>(0.0h), vec4<f16>(0.0h), vec4<f16>(0.0h));\n    if (y >= 0 && y < h4 && x >= 0 && x < w4) {{\n        let p = (u32(y) * u32(w4) + u32(x)) * 8u;\n        q = array<vec4<f16>, 8>(src[p], src[p + 1u], src[p + 2u], src[p + 3u], src[p + 4u], src[p + 5u], src[p + 6u], src[p + 7u]);\n    }}\n"
                );
                for k in j.saturating_sub(2)..=j.min(3) {
                    let tap = ky * 3 + j - k;
                    for ci in 0..32 {
                        body += &format!(
                            "    s{k} = fma(vec3<f32>(f32(q[{}].{})), wts.w[{}].xyz, s{k});\n",
                            ci / 4,
                            ["x", "y", "z", "w"][ci % 4],
                            ci * 9 + tap
                        );
                    }
                }
            } else {
                body += &format!(
                    "    {{\n    let y = ly + {ky} - 1;\n    let x = lx + {j} - 1;\n    var q = array<vec4<u32>, 4>(vec4<u32>(0u), vec4<u32>(0u), vec4<u32>(0u), vec4<u32>(0u));\n    if (y >= 0 && y < h4 && x >= 0 && x < w4) {{\n        let p = (u32(y) * u32(w4) + u32(x)) * 4u;\n        q = array<vec4<u32>, 4>(src[p], src[p + 1u], src[p + 2u], src[p + 3u]);\n    }}\n"
                );
                for word in 0..16 {
                    body += &format!(
                        "    let v{word} = unpack2x16float(q[{}].{});\n",
                        word / 4,
                        ["x", "y", "z", "w"][word % 4]
                    );
                }
                for k in j.saturating_sub(2)..=j.min(3) {
                    let tap = ky * 3 + j - k;
                    for ci in 0..32 {
                        body += &format!(
                            "    s{k} = fma(vec3<f32>(v{}.{}), wts.w[{}].xyz, s{k});\n",
                            ci / 2,
                            ["x", "y"][ci % 2],
                            ci * 9 + tap
                        );
                    }
                }
            }
            body += "    }\n";
        }
    }
    let enable = if use_f16 { "enable f16;\n" } else { "" };
    let src_ty = if use_f16 { "vec4<f16>" } else { "vec4<u32>" };
    format!(
        r#"{enable}
struct Place {{ fw: u32, fh: u32, rx: u32, ry: u32, tw: u32, th: u32, cx: u32, cy: u32, cw: u32, ch: u32, p0: u32, p1: u32 }}
struct Last {{ w: array<vec4<f32>, 288>, b: vec4<f32> }}
@group(0) @binding(0) var<uniform> place: Place;
@group(0) @binding(1) var<storage, read> src: array<{src_ty}>;
@group(0) @binding(2) var<uniform> wts: Last;
@group(0) @binding(3) var<storage, read> pixels: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> out: array<vec4<f32>>;

fn px(x: u32, y: u32) -> vec3<f32> {{
    return pixels[y * place.fw + x].rgb;
}}

fn base(gx: u32, gy: u32) -> vec3<f32> {{
    let sx = max((f32(gx) + 0.5) / 4.0 - 0.5, 0.0);
    let sy = max((f32(gy) + 0.5) / 4.0 - 0.5, 0.0);
    let x0 = min(u32(sx), place.fw - 1u);
    let y0 = min(u32(sy), place.fh - 1u);
    let x1 = min(x0 + 1u, place.fw - 1u);
    let y1 = min(y0 + 1u, place.fh - 1u);
    let fx = sx - f32(x0);
    let fy = sy - f32(y0);
    return mix(mix(px(x0, y0), px(x1, y0), fx), mix(px(x0, y1), px(x1, y1), fx), fy);
}}

fn rgb(s: vec3<f32>, gx: u32, gy: u32) -> vec3<f32> {{
    let b = base(gx, gy);
    let c = clamp(b, vec3<f32>(0.0), vec3<f32>(1.0));
    return clamp(c + s, vec3<f32>(0.0), vec3<f32>(1.0)) + (b - c);
}}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
    if (id.x >= place.cw || id.y >= place.ch * 4u) {{
        return;
    }}
    let gx = (place.cx + id.x) * 4u;
    let gy = place.cy * 4u + id.y;
    let lx = i32(gx - place.rx * 4u);
    let ly = i32(gy - place.ry * 4u);
    let w4 = i32(place.tw * 4u);
    let h4 = i32(place.th * 4u);
    var s0 = wts.b.xyz;
    var s1 = wts.b.xyz;
    var s2 = wts.b.xyz;
    var s3 = wts.b.xyz;
{body}
    let a = rgb(s0, gx, gy);
    let b = rgb(s1, gx + 1u, gy);
    let c = rgb(s2, gx + 2u, gy);
    let d = rgb(s3, gx + 3u, gy);
    let q = gy * place.fw * 4u + gx;
    out[q] = vec4<f32>(a, 1.0);
    out[q + 1u] = vec4<f32>(b, 1.0);
    out[q + 2u] = vec4<f32>(c, 1.0);
    out[q + 3u] = vec4<f32>(d, 1.0);
}}
"#
    )
}

fn last_weights(c: &Conv) -> Vec<f32> {
    let mut w = vec![0f32; 289 * 4];
    for ci in 0..c.cin {
        for tap in 0..9 {
            for co in 0..c.cout {
                w[(ci * 9 + tap) * 4 + co] = c.weights[(co * c.cin + ci) * 9 + tap];
            }
        }
    }
    w[288 * 4..288 * 4 + c.cout].copy_from_slice(&c.bias);
    w
}

struct Layer {
    pipeline: usize,
    cout: usize,
    weights: wgpu::Buffer,
    bias: wgpu::Buffer,
    alpha: Option<wgpu::Buffer>,
}

impl Layer {
    fn gpu_bytes(&self) -> u64 {
        self.weights.size() + self.bias.size() + self.alpha.as_ref().map_or(0, wgpu::Buffer::size)
    }
}

struct Gpu {
    extract: Layer,
    forward: Vec<Layer>,
    backward: Vec<Layer>,
    fusion: Layer,
    up1: Layer,
    up2: Layer,
    last: wgpu::Buffer,
}

impl Gpu {
    fn gpu_bytes(&self) -> u64 {
        self.extract.gpu_bytes()
            + self.forward.iter().map(Layer::gpu_bytes).sum::<u64>()
            + self.backward.iter().map(Layer::gpu_bytes).sum::<u64>()
            + self.fusion.gpu_bytes()
            + self.up1.gpu_bytes()
            + self.up2.gpu_bytes()
            + self.last.size()
    }
}

fn weights_bytes(wino_coop: bool, fusion_coop: bool) -> u64 {
    let wino_taps = if wino_coop { 9u64 } else { 16 };
    let extract = (PADDED * 9 * FEATURES * 4 + FEATURES * 4 * 2) as u64;
    let body = 2
        * BLOCKS as u64
        * (wino_taps * (FEATURES * FEATURES * 2) as u64 + (FEATURES * 4 * 2) as u64);
    let fusion_elem = if fusion_coop { 2u64 } else { 4 };
    let fusion = (2 * FEATURES * FEATURES) as u64 * fusion_elem + (FEATURES * 4) as u64;
    let up1 = wino_taps * (FEATURES * 4 * FEATURES * 2) as u64 + (4 * FEATURES * 4 * 2) as u64;
    let up2 = wino_taps * (FEATURES * 4 * 32 * 2) as u64 + (4 * 32 * 4 * 2) as u64;
    let last = 289 * 4 * 4;
    let none = 4;
    none + extract + body + fusion + up1 + up2 + last
}

fn frame_bytes((w, h): (usize, usize), count: usize) -> u64 {
    let px = (w as u64) * (h as u64);
    let feat = px * FEATURES as u64 * 2;
    32 + count as u64 * px * RGB as u64 + px * PADDED as u64 * 2 + (7 + count as u64) * feat
}

fn carry_bytes((w, h): (usize, usize)) -> u64 {
    (w as u64) * (h as u64) * FEATURES as u64 * 2
}

fn tiles_bytes((w, h): (usize, usize)) -> u64 {
    let side = (TILE + 2 * MARGIN) as u64;
    let jobs = spans(h).len() as u64 * spans(w).len() as u64 * (32 + 32 + 48);
    let s1 = side * side * 4 * FEATURES as u64 * 2;
    let s2 = side * side * 16 * 32 * 2;
    let out = (w as u64) * (h as u64) * u64::from(SCALE * SCALE) * RGB as u64;
    jobs + s1 + s2 + out
}

fn work_bytes(size: (usize, usize), count: usize) -> u64 {
    let px = (size.0 as u64) * (size.1 as u64);
    let in_held = count as u64 * px * RGB as u64;
    let out_held = count as u64 * px * u64::from(SCALE * SCALE) * RGB as u64;
    frame_bytes(size, count) + carry_bytes(size) + tiles_bytes(size) + in_held + out_held
}

fn plan_bytes(size: (usize, usize), count: usize, wino_coop: bool, fusion_coop: bool) -> u64 {
    weights_bytes(wino_coop, fusion_coop) + work_bytes(size, count)
}

fn max_buffer_bytes((w, h): (usize, usize)) -> u64 {
    let side = (TILE + 2 * MARGIN) as u64;
    let s1 = side * side * 4 * FEATURES as u64 * 2;
    let s2 = side * side * 16 * 32 * 2;
    let px = (w as u64) * (h as u64);
    let feat = px * FEATURES as u64 * 2;
    let out = px * u64::from(SCALE * SCALE) * RGB as u64;
    s1.max(s2).max(feat).max(out)
}

fn gigabytes(b: u64) -> String {
    format!("{:.1}", b as f64 / 1e9)
}

fn check_fit_for(
    (w, h): (usize, usize),
    need: u64,
    max_buf: u64,
    room: Option<u64>,
) -> Result<u64> {
    let largest = max_buffer_bytes((w, h));
    if largest > max_buf {
        return Err(Error::Invalid(format!(
            "the AI Fast upscaler needs a {} GB GPU buffer at {w}x{h}, and this GPU allows {} GB",
            gigabytes(largest),
            gigabytes(max_buf)
        )));
    }
    if let Some(room) = room
        && need > room
    {
        return Err(Error::Invalid(format!(
            "the AI Fast upscaler needs about {} GB of GPU memory at {w}x{h}, and {} GB of this GPU is free",
            gigabytes(need),
            gigabytes(room)
        )));
    }
    Ok(need)
}

struct Span {
    core: (usize, usize),
    read: (usize, usize),
}

fn spans(n: usize) -> Vec<Span> {
    let count = n.div_ceil(TILE).max(1);
    let each = n.div_ceil(count);
    (0..count)
        .map(|k| {
            let core = (k * each, ((k + 1) * each).min(n));
            Span {
                core,
                read: (core.0.saturating_sub(MARGIN), (core.1 + MARGIN).min(n)),
            }
        })
        .collect()
}

const WHAT: &str = "the AI Fast upscaler";

fn checked<T>(device: &wgpu::Device, run: impl FnOnce() -> Result<T>) -> Result<T> {
    compute::checked(device, WHAT, run)
}

struct Pipelines {
    convs: Vec<(Shape, wgpu::ComputePipeline)>,
    pack: wgpu::ComputePipeline,
    last: wgpu::ComputePipeline,
}

struct Frame {
    w: usize,
    h: usize,
    count: usize,
    size: wgpu::Buffer,
    rgb: Vec<wgpu::Buffer>,
    input: wgpu::Buffer,
    feats: wgpu::Buffer,
    xa: wgpu::Buffer,
    xb: wgpu::Buffer,
    zero: wgpu::Buffer,
    states: Vec<wgpu::Buffer>,
    back: [wgpu::Buffer; 2],
    fused: wgpu::Buffer,
}

#[cfg(test)]
impl Frame {
    fn gpu_bytes(&self) -> u64 {
        self.size.size()
            + self.rgb.iter().map(wgpu::Buffer::size).sum::<u64>()
            + self.input.size()
            + self.feats.size()
            + self.xa.size()
            + self.xb.size()
            + self.zero.size()
            + self.states.iter().map(wgpu::Buffer::size).sum::<u64>()
            + self.back[0].size()
            + self.back[1].size()
            + self.fused.size()
    }
}

struct Job {
    tw: usize,
    th: usize,
    cw: usize,
    ch: usize,
    size1: wgpu::Buffer,
    size2: wgpu::Buffer,
    place: wgpu::Buffer,
}

struct Tiles {
    size: (usize, usize),
    jobs: Vec<Job>,
    s1: wgpu::Buffer,
    s2: wgpu::Buffer,
    out: wgpu::Buffer,
    shown: u64,
}

#[cfg(test)]
impl Tiles {
    fn gpu_bytes(&self) -> u64 {
        let jobs: u64 = self
            .jobs
            .iter()
            .map(|j| j.size1.size() + j.size2.size() + j.place.size())
            .sum();
        jobs + self.s1.size() + self.s2.size() + self.out.size()
    }
}

const GROUPS_KEPT: usize = 2048;

struct Carry {
    device_id: u64,
    size: (usize, usize),
    buffer: wgpu::Buffer,
    valid: bool,
}

type CarrySlot = Arc<Mutex<Option<Carry>>>;

struct Engine {
    device: wgpu::Device,
    queue: wgpu::Queue,
    id: u64,
    wino_coop: Option<u32>,
    fusion_coop: Option<u32>,
    pipelines: Pipelines,
    none: wgpu::Buffer,
    net: Option<Gpu>,
    net_lent: Option<vidcut_media::memory::Lent>,
    frame: Option<Frame>,
    tiles: Option<Tiles>,
    pending: Option<Pending>,
    groups: RefCell<Groups>,
    listed: Option<vidcut_media::gpus::Gpu>,
    lent: Option<vidcut_media::memory::Lent>,
}

type Rest = Box<dyn FnOnce(Result<Vec<Held>>) + Send>;

type Groups = Lru<(wgpu::ComputePipeline, Vec<wgpu::Buffer>), wgpu::BindGroup, GROUPS_KEPT>;

struct Pending {
    cancelled: Arc<AtomicBool>,
    wanted: usize,
    size: (usize, usize),
    outs: Vec<Option<Held>>,
    carry: CarrySlot,
    rest: Rest,
}

fn pipeline(device: &wgpu::Device, source: String) -> wgpu::ComputePipeline {
    compute::pipeline(device, "upscale", source)
}

fn buffer(device: &wgpu::Device, size: usize, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    compute::buffer(device, "upscale", size, usage)
}

fn blocks(n: usize) -> u32 {
    n.div_ceil(BLOCK) as u32
}

impl Engine {
    fn open() -> std::result::Result<Self, String> {
        let on = vidcut_media::card::offscreen()
            .map_err(|e| format!("no GPU for the AI Fast upscaler: {e}"))?;
        let (device, queue) = on.card.handles();
        let (device, queue) = (device.clone(), queue.clone());
        let limits = device.limits();
        if limits.max_compute_workgroup_storage_size < SHARED
            || limits.max_compute_invocations_per_workgroup < 256
        {
            return Err(format!(
                "{} has too little workgroup memory for the AI Fast upscaler",
                on.adapter.name
            ));
        }
        let (features, shared_bytes, raw_coop) = on.compute_info();
        let use_f16 = !compute::ref_math() && features.contains(wgpu::Features::SHADER_F16);
        let coop = if compute::ref_math() || compute::coop_disabled() {
            None
        } else {
            raw_coop
        };
        let wino_coop = coop.filter(|&t| {
            shared_bytes
                >= if t == 16 {
                    CONV3X3_COOP16_SHARED
                } else {
                    CONV3X3_COOP8_SHARED
                }
        });
        let fusion_coop = coop.filter(|&t| {
            shared_bytes
                >= if t == 16 {
                    FUSION_COOP16_SHARED
                } else {
                    FUSION_COOP8_SHARED
                }
        });
        let listed = vidcut_media::gpus::of(on.adapter.vendor, on.adapter.device);
        super::runs_on(Upscaler::AiFast, on.adapter.name.clone());
        let made = checked(&device, || {
            let convs = [
                Shape::new(PADDED, FEATURES, 3, true, false, false),
                Shape::new(FEATURES, FEATURES, 3, true, false, false),
                Shape::new(FEATURES, FEATURES, 3, true, false, true),
                Shape::new(2 * FEATURES, FEATURES, 1, false, true, false),
                Shape::new(FEATURES, 4 * FEATURES, 3, true, false, false),
                Shape::new(FEATURES, 4 * 32, 3, true, false, false),
            ]
            .into_iter()
            .map(|shape| {
                let source = if shape.wino {
                    match wino_coop {
                        Some(tile) => conv3x3_coop_shader(
                            tile,
                            shape.cout,
                            shape.act,
                            shape.sum,
                            shape.shuffle,
                        ),
                        None => wino_shader(shape.cout, shape.act, shape.sum, shape.shuffle),
                    }
                } else if shape.join
                    && let Some(tile) = fusion_coop
                {
                    fusion_coop_shader(tile)
                } else {
                    conv_shader(shape)
                };
                (shape, pipeline(&device, source))
            })
            .collect();
            let pipelines = Pipelines {
                convs,
                pack: pipeline(&device, PACK.into()),
                last: pipeline(&device, last_shader(use_f16)),
            };
            let none = compute::buffer_with(
                &device,
                "upscale-none",
                &[0; 4],
                wgpu::BufferUsages::STORAGE,
            );
            Ok((pipelines, none))
        });
        let (pipelines, none) = made.map_err(|e| e.to_string())?;
        Ok(Self {
            device,
            queue,
            id: on.card.id(),
            wino_coop,
            fusion_coop,
            pipelines,
            none,
            net: None,
            net_lent: None,
            frame: None,
            tiles: None,
            pending: None,
            groups: RefCell::new(Lru::new()),
            listed,
            lent: None,
        })
    }

    fn max_buf(&self) -> u64 {
        let limits = self.device.limits();
        limits
            .max_buffer_size
            .min(limits.max_storage_buffer_binding_size)
    }

    fn check_size(&mut self, (w, h): (u32, u32)) -> Result<()> {
        self.finish();
        if self.frame.is_some() || self.tiles.is_some() {
            self.frame = None;
            self.tiles = None;
            self.groups.get_mut().clear();
            self.lent = None;
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        }
        let size = (w as usize, h as usize);
        let need = if self.net.is_some() {
            work_bytes(size, FRAMES)
        } else {
            plan_bytes(
                size,
                FRAMES,
                self.wino_coop.is_some(),
                self.fusion_coop.is_some(),
            )
        };
        let room = self.listed.as_ref().and_then(vidcut_media::memory::room_on);
        check_fit_for(size, need, self.max_buf(), room).map(drop)
    }

    fn lend(&mut self, size: (usize, usize), count: usize) -> Result<()> {
        self.lent = None;
        let room = self.listed.as_ref().and_then(vidcut_media::memory::room_on);
        let need = check_fit_for(size, work_bytes(size, count), self.max_buf(), room)?;
        self.lent = self
            .listed
            .as_ref()
            .zip(room)
            .and_then(|(on, room)| vidcut_media::memory::lend_on(on, need, room));
        Ok(())
    }

    fn storage(&self, data: &[u8]) -> wgpu::Buffer {
        compute::buffer_with(
            &self.device,
            "upscale-weights",
            data,
            wgpu::BufferUsages::STORAGE,
        )
    }

    fn layer(&self, c: &Conv, alpha: Option<f32>, sum: bool) -> Layer {
        let size = if c.weights.len() == c.cin * c.cout {
            1
        } else {
            3
        };
        let wino = size == 3 && c.cin == FEATURES;
        let join = c.cin == 2 * FEATURES;
        let (cin, cout, weights, bias) = if wino {
            let w = if self.wino_coop.is_some() {
                conv3x3_coop_weights(c)
            } else {
                winograd(c)
            };
            (c.cin, c.cout, w, c.bias.clone())
        } else {
            laid_out(c, size)
        };
        let shape = Shape::new(cin, cout, size, alpha.is_some(), join, sum);
        let pipeline = self
            .pipelines
            .convs
            .iter()
            .position(|(key, _)| *key == shape)
            .expect("a pipeline for each layer");
        let half_weights = wino || (join && self.fusion_coop.is_some());
        Layer {
            pipeline,
            cout,
            weights: self.storage(&if half_weights {
                halves(&weights)
            } else {
                bytes(&weights)
            }),
            bias: self.storage(&bytes(&bias)),
            alpha: alpha.map(|a| self.storage(&bytes(&vec![a; cout]))),
        }
    }

    fn load_net(&mut self, net: &Net) {
        let listed = self.listed.as_ref();
        let room = listed.and_then(vidcut_media::memory::room_on);
        let gpu = Gpu {
            extract: self.layer(&net.extract, Some(LEAK), false),
            forward: net
                .forward
                .iter()
                .enumerate()
                .map(|(k, c)| self.layer(c, Some(LEAK), k == 0))
                .collect(),
            backward: net
                .backward
                .iter()
                .enumerate()
                .map(|(k, c)| self.layer(c, Some(LEAK), k == 0))
                .collect(),
            fusion: self.layer(&net.fusion, None, false),
            up1: self.layer(&net.up1, Some(net.up1_alpha), false),
            up2: self.layer(&net.up2, Some(net.up2_alpha), false),
            last: compute::buffer_with(
                &self.device,
                "upscale-last",
                &bytes(&last_weights(&net.last)),
                wgpu::BufferUsages::UNIFORM,
            ),
        };
        let bytes = gpu.gpu_bytes() + self.none.size();
        self.net_lent = listed
            .zip(room)
            .and_then(|(on, room)| vidcut_media::memory::lend_on(on, bytes, room));
        self.net = Some(gpu);
    }

    fn load(&mut self) -> Result<()> {
        if self.net.is_some() {
            return Ok(());
        }
        let dir = vidcut_project::dirs::models();
        get_ready(&dir, false)?;
        let net = read(&dir.join(WEIGHTS.name))?;
        self.load_net(&net);
        Ok(())
    }

    fn make_frame(&mut self, (w, h): (usize, usize), count: usize) {
        if self
            .frame
            .as_ref()
            .is_some_and(|f| f.w == w && f.h == h && f.count >= count)
        {
            return;
        }
        self.frame = None;
        self.groups.get_mut().clear();
        use wgpu::BufferUsages as U;
        let px = w * h;
        let feat = px * FEATURES * 2;
        let d = &self.device;
        self.frame = Some(Frame {
            w,
            h,
            count,
            size: buffer(d, 32, U::UNIFORM | U::COPY_DST),
            rgb: (0..count)
                .map(|_| buffer(d, px * RGB, U::STORAGE | U::COPY_DST))
                .collect(),
            input: buffer(d, px * PADDED * 2, U::STORAGE),
            feats: buffer(d, feat, U::STORAGE),
            xa: buffer(d, feat, U::STORAGE),
            xb: buffer(d, feat, U::STORAGE),
            zero: buffer(d, feat, U::STORAGE),
            states: (0..count)
                .map(|_| buffer(d, feat, U::STORAGE | U::COPY_SRC))
                .collect(),
            back: [
                buffer(d, feat, U::STORAGE),
                buffer(d, feat, U::STORAGE | U::COPY_SRC | U::COPY_DST),
            ],
            fused: buffer(d, feat, U::STORAGE),
        });
    }

    fn make_tiles(&mut self) {
        self.groups.get_mut().clear();
        let f = self.frame.as_ref().expect("frame made");
        let (w, h) = (f.w, f.h);
        use wgpu::BufferUsages as U;
        let uniform = |v: &[usize]| {
            let v: Vec<u32> = v.iter().map(|&x| x as u32).collect();
            compute::buffer_with(&self.device, "upscale-tile", &words(&v), U::UNIFORM)
        };
        let mut jobs = Vec::new();
        for row in spans(h) {
            for col in spans(w) {
                let (tw, th) = (col.read.1 - col.read.0, row.read.1 - row.read.0);
                let (cw, ch) = (col.core.1 - col.core.0, row.core.1 - row.core.0);
                let (rx, ry) = (col.read.0, row.read.0);
                jobs.push(Job {
                    tw,
                    th,
                    cw,
                    ch,
                    size1: uniform(&[tw, th, w, rx, ry, 0, 0, 0]),
                    size2: uniform(&[tw * 2, th * 2, tw * 2, 0, 0, 0, 0, 0]),
                    place: uniform(&[w, h, rx, ry, tw, th, col.core.0, row.core.0, cw, ch, 0, 0]),
                });
            }
        }
        let side = TILE + 2 * MARGIN;
        let (p2, p4) = (side * side * 4, side * side * 16);
        let shown = w * h * (SCALE * SCALE) as usize * RGB;
        let d = &self.device;
        self.tiles = Some(Tiles {
            size: (w, h),
            jobs,
            s1: buffer(d, p2 * FEATURES * 2, U::STORAGE),
            s2: buffer(d, p4 * 32 * 2, U::STORAGE),
            out: buffer(d, shown, U::STORAGE | U::COPY_SRC),
            shown: shown as u64,
        });
    }

    fn conv(
        &self,
        pass: &mut wgpu::ComputePass,
        layer: &Layer,
        (size, src, dst): (&wgpu::Buffer, &[&wgpu::Buffer], &wgpu::Buffer),
        (w, h): (usize, usize),
    ) {
        let (shape, pipeline) = &self.pipelines.convs[layer.pipeline];
        let mut buffers = vec![
            size,
            src[0],
            &layer.weights,
            &layer.bias,
            layer.alpha.as_ref().unwrap_or(&self.none),
            dst,
        ];
        buffers.extend(&src[1..]);
        let bind = self.bound(pipeline, &buffers);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        let (x, y, z) = if shape.wino {
            if let Some(tile) = self.wino_coop {
                let bn = conv3x3_coop_bn(tile, layer.cout) as usize;
                (
                    layer.cout / bn,
                    w.div_ceil(tile as usize),
                    h.div_ceil(BLOCK / 2),
                )
            } else {
                (layer.cout / 32, w.div_ceil(BLOCK), h.div_ceil(BLOCK / 2))
            }
        } else if shape.join
            && let Some(tile) = self.fusion_coop
        {
            let bm = 8 * tile as usize;
            let tiles = (w * h).div_ceil(bm);
            let gx = tiles.min(65535);
            (gx, tiles.div_ceil(gx.max(1)), 1)
        } else {
            (
                w.div_ceil(BLOCK),
                h.div_ceil(BLOCK),
                layer.cout.div_ceil(OUT_BLOCK),
            )
        };
        pass.dispatch_workgroups(x as u32, y as u32, z as u32);
    }

    fn bound(
        &self,
        pipeline: &wgpu::ComputePipeline,
        buffers: &[&wgpu::Buffer],
    ) -> wgpu::BindGroup {
        let key = (
            pipeline.clone(),
            buffers.iter().map(|b| (*b).clone()).collect(),
        );
        let mut groups = self.groups.borrow_mut();
        if let Some(bind) = groups.get(&key) {
            return bind.clone();
        }
        let bind = group(&self.device, pipeline, buffers);
        groups.insert(key, bind.clone());
        bind
    }

    fn simple(
        &self,
        pass: &mut wgpu::ComputePass,
        pipeline: &wgpu::ComputePipeline,
        buffers: &[&wgpu::Buffer],
        (x, y): (u32, u32),
    ) {
        let bind = self.bound(pipeline, buffers);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups(x, y, 1);
    }

    fn chain(
        &self,
        pass: &mut wgpu::ComputePass,
        layers: &[Layer],
        (i, prev, dst): (usize, &wgpu::Buffer, &wgpu::Buffer),
    ) {
        let f = self.frame.as_ref().expect("frame made");
        let (w, h) = (f.w, f.h);
        let net = self.net.as_ref().expect("loaded");
        self.simple(
            pass,
            &self.pipelines.pack,
            &[&f.size, &f.rgb[i], &f.input],
            (blocks(w), blocks(h)),
        );
        self.conv(pass, &net.extract, (&f.size, &[&f.input], &f.feats), (w, h));
        let last = layers.len() - 1;
        for (k, layer) in layers.iter().enumerate() {
            let (src, out) = if k % 2 == 0 {
                (&f.xa, &f.xb)
            } else {
                (&f.xb, &f.xa)
            };
            let out = if k == last { dst } else { out };
            let srcs: &[&wgpu::Buffer] = if k == 0 { &[&f.feats, prev] } else { &[src] };
            self.conv(pass, layer, (&f.size, srcs, out), (w, h));
        }
    }

    fn save_carry(
        &self,
        enc: &mut wgpu::CommandEncoder,
        src: &wgpu::Buffer,
        size: (usize, usize),
        carry: &CarrySlot,
    ) {
        use wgpu::BufferUsages as U;
        let feat = size.0 * size.1 * FEATURES * 2;
        let mut slot = carry.lock().unwrap_or_else(PoisonError::into_inner);
        let reuse = slot
            .as_ref()
            .is_some_and(|c| c.device_id == self.id && c.size == size);
        if !reuse {
            *slot = Some(Carry {
                device_id: self.id,
                size,
                buffer: buffer(&self.device, feat, U::COPY_SRC | U::COPY_DST),
                valid: false,
            });
        }
        let c = slot.as_mut().expect("carry buffer");
        enc.copy_buffer_to_buffer(src, 0, &c.buffer, 0, feat as u64);
        c.valid = true;
    }

    fn wanted_first(
        &mut self,
        frames: &[wgpu::Buffer],
        (w, h): (usize, usize),
        wanted: usize,
        keep_carry: bool,
        carry: &CarrySlot,
    ) -> Result<Held> {
        let device = self.device.clone();
        checked(&device, || {
            let clock = Instant::now();
            self.load()?;
            let fits = self
                .frame
                .as_ref()
                .is_some_and(|f| f.w == w && f.h == h && f.count >= frames.len())
                && self.tiles.as_ref().is_some_and(|t| t.size == (w, h));
            if !fits {
                self.frame = None;
                self.tiles = None;
                self.groups.get_mut().clear();
                self.lent = None;
                let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
                self.lend((w, h), frames.len())?;
            }
            self.make_frame((w, h), frames.len());
            if self.tiles.as_ref().is_none_or(|t| t.size != (w, h)) {
                self.make_tiles();
            }
            let f = self.frame.as_ref().expect("frame made");
            self.queue.write_buffer(
                &f.size,
                0,
                &words(&[w as u32, h as u32, w as u32, 0, 0, 0, 0, 0]),
            );
            let incoming = {
                let mut slot = carry.lock().unwrap_or_else(PoisonError::into_inner);
                slot.as_mut().and_then(|c| {
                    let ok = keep_carry && c.valid && c.device_id == self.id && c.size == (w, h);
                    c.valid = false;
                    ok.then(|| c.buffer.clone())
                })
            };
            let net = self.net.as_ref().expect("loaded");
            let n = frames.len();
            let mut enc = self.device.create_command_encoder(&Default::default());
            for (rgb, into) in frames.iter().zip(&f.rgb) {
                if rgb.size() < into.size() {
                    return Err(Error::Invalid(format!(
                        "the AI Fast upscaler got a picture of {} bytes for {w}x{h}",
                        rgb.size()
                    )));
                }
                enc.copy_buffer_to_buffer(rgb, 0, into, 0, into.size());
            }
            if let Some(prev_state) = &incoming {
                enc.copy_buffer_to_buffer(prev_state, 0, &f.back[1], 0, f.back[1].size());
            }
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                for i in 0..=wanted {
                    let prev = if i == 0 {
                        if incoming.is_some() {
                            &f.back[1]
                        } else {
                            &f.zero
                        }
                    } else {
                        &f.states[i - 1]
                    };
                    self.chain(&mut pass, &net.forward, (i, prev, &f.states[i]));
                }
                for i in (wanted..n).rev() {
                    let prev = if i + 1 == n {
                        &f.zero
                    } else {
                        &f.states[i + 1]
                    };
                    let dst = if i == wanted {
                        &f.back[0]
                    } else {
                        &f.states[i]
                    };
                    self.chain(&mut pass, &net.backward, (i, prev, dst));
                }
                self.conv(
                    &mut pass,
                    &net.fusion,
                    (&f.size, &[&f.states[wanted], &f.back[0]], &f.fused),
                    (w, h),
                );
                self.enlarge(&mut pass, wanted);
            }
            if wanted + 1 == n {
                self.save_carry(&mut enc, &f.states[wanted], (w, h), carry);
            }
            let first = self.kept(&mut enc);
            self.queue.submit([enc.finish()]);
            vidcut_project::debug!(
                "upscale",
                "{n} frames at {w}x{h}: frame {wanted} in {:.0} ms",
                clock.elapsed().as_secs_f64() * 1e3
            );
            Ok(first)
        })
    }

    fn finish(&mut self) {
        let Some(Pending {
            cancelled,
            wanted,
            size,
            mut outs,
            carry,
            rest,
        }) = self.pending.take()
        else {
            return;
        };
        let device = self.device.clone();
        let done = checked(&device, || {
            self.others(&cancelled, wanted, size, &mut outs, &carry)
        })
        .and_then(|()| {
            outs.into_iter()
                .map(|o| {
                    o.ok_or_else(|| Error::Invalid("the AI Fast upscaler lost a frame".into()))
                })
                .collect()
        });
        rest(done);
    }

    fn others(
        &self,
        cancelled: &AtomicBool,
        wanted: usize,
        (w, h): (usize, usize),
        outs: &mut [Option<Held>],
        carry: &CarrySlot,
    ) -> Result<()> {
        let clock = Instant::now();
        let f = self.frame.as_ref().expect("frame made");
        let net = self.net.as_ref().expect("loaded");
        let n = outs.len();
        let ahead = [&f.states[wanted], &f.back[1]];
        let later = (wanted + 1..n).map(|i| (i, true));
        let earlier = (0..wanted).rev().map(|i| (i, false));
        for (i, forward) in later.chain(earlier) {
            if cancelled.load(Ordering::Relaxed) {
                return Err(Error::Invalid(vidcut_media::cancel::CANCELLED.into()));
            }
            let mut enc = self.device.create_command_encoder(&Default::default());
            let mut save_src = None;
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                let (fwd, bwd) = if forward {
                    let j = i - wanted;
                    let (prev, dst) = (ahead[(j + 1) % 2], ahead[j % 2]);
                    self.chain(&mut pass, &net.forward, (i, prev, dst));
                    if i + 1 == n {
                        save_src = Some(dst);
                    }
                    (dst, &f.states[i])
                } else {
                    let j = wanted - i;
                    let (prev, dst) = (&f.back[(j + 1) % 2], &f.back[j % 2]);
                    self.chain(&mut pass, &net.backward, (i, prev, dst));
                    (&f.states[i], dst)
                };
                self.conv(
                    &mut pass,
                    &net.fusion,
                    (&f.size, &[fwd, bwd], &f.fused),
                    (w, h),
                );
                self.enlarge(&mut pass, i);
            }
            if let Some(src) = save_src {
                self.save_carry(&mut enc, src, (w, h), carry);
            }
            outs[i] = Some(self.kept(&mut enc));
            self.queue.submit([enc.finish()]);
        }
        vidcut_project::debug!(
            "upscale",
            "{n} frames at {w}x{h}: the other frames in {:.0} ms",
            clock.elapsed().as_secs_f64() * 1e3
        );
        Ok(())
    }

    fn enlarge(&self, pass: &mut wgpu::ComputePass, i: usize) {
        let f = self.frame.as_ref().expect("frame made");
        let t = self.tiles.as_ref().expect("tiles made");
        let net = self.net.as_ref().expect("loaded");
        for job in &t.jobs {
            let (tw, th) = (job.tw, job.th);
            self.conv(pass, &net.up1, (&job.size1, &[&f.fused], &t.s1), (tw, th));
            self.conv(
                pass,
                &net.up2,
                (&job.size2, &[&t.s1], &t.s2),
                (tw * 2, th * 2),
            );
            self.simple(
                pass,
                &self.pipelines.last,
                &[&job.place, &t.s2, &net.last, &f.rgb[i], &t.out],
                (blocks(job.cw), blocks(job.ch * 4)),
            );
        }
    }

    fn kept(&self, enc: &mut wgpu::CommandEncoder) -> Held {
        use wgpu::BufferUsages as U;
        let t = self.tiles.as_ref().expect("tiles made");
        let out = buffer(
            &self.device,
            t.shown as usize,
            U::STORAGE | U::COPY_SRC | U::COPY_DST,
        );
        enc.copy_buffer_to_buffer(&t.out, 0, &out, 0, t.shown);
        Held::new(out, (&self.device, &self.queue), self.id)
    }
}

static ENGINE: super::Slot<Engine> = super::Slot::new();

impl super::Network for Engine {
    const UPSCALER: Upscaler = Upscaler::AiFast;

    fn start() -> std::result::Result<Self, String> {
        Engine::open()
    }

    fn free(&mut self) {
        self.frame = None;
        self.tiles = None;
        self.groups.get_mut().clear();
        self.lent = None;
    }

    fn busy(&self) -> bool {
        self.pending.is_some()
    }
}

pub(crate) fn release() {
    ENGINE.release();
}

fn with_engine<T>(run: impl FnOnce(&mut Engine) -> Result<T>) -> Result<T> {
    ENGINE.with(run)
}

pub(crate) struct Run {
    size: (usize, usize),
    want: Option<i64>,
    last_index: Option<i64>,
    frames: Vec<(i64, Option<i64>, wgpu::Buffer)>,
    sink: Arc<Mutex<super::Sink>>,
    carry: CarrySlot,
    cancelled: Arc<AtomicBool>,
}

impl Run {
    pub(crate) fn new(size: (u32, u32), want: i64, sink: super::Sink) -> Self {
        Self {
            size: (size.0 as usize, size.1 as usize),
            want: Some(want),
            last_index: None,
            frames: Vec::new(),
            sink: Arc::new(Mutex::new(sink)),
            carry: Arc::new(Mutex::new(None)),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    fn run(&mut self) -> Result<Vec<super::Out>> {
        let frames = std::mem::take(&mut self.frames);
        let contiguous = self
            .last_index
            .is_some_and(|prev| frames.first().is_some_and(|f| f.0 == prev + 1));
        self.last_index = frames.last().map(|f| f.0);
        let wanted = match self.want {
            Some(w) => match frames.iter().position(|f| f.0 == w) {
                Some(pos) => {
                    self.want = None;
                    pos
                }
                None => 0,
            },
            None => 0,
        };
        let meta: Vec<(i64, Option<i64>)> = frames.iter().map(|f| (f.0, f.1)).collect();
        let rgbs: Vec<wgpu::Buffer> = frames.into_iter().map(|f| f.2).collect();
        let (index, pts) = meta[wanted];
        let sink = Arc::clone(&self.sink);
        let rest = move |big: Result<Vec<Held>>| {
            let mut sink = sink.lock().unwrap_or_else(PoisonError::into_inner);
            (sink)(big.map(|outs| {
                meta.iter()
                    .zip(outs)
                    .map(|(&(index, pts), held)| super::Out {
                        index,
                        pts,
                        picture: super::Picture::Held(held),
                    })
                    .collect()
            }));
        };
        let held = upscale(
            &rgbs,
            self.size,
            wanted,
            contiguous,
            (Arc::clone(&self.carry), Arc::clone(&self.cancelled)),
            rest,
        )?;
        Ok(vec![super::Out {
            index,
            pts,
            picture: super::Picture::Held(held),
        }])
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl super::Run for Run {
    fn want(&mut self, index: i64) {
        self.want = Some(index);
    }

    fn push(
        &mut self,
        index: i64,
        pts: Option<i64>,
        rgb: &vidcut_media::ffmpeg::frame::Video,
    ) -> Result<Vec<super::Out>> {
        if !vidcut_media::card::held::is_float(rgb) {
            return Err(Error::Invalid(
                "the AI Fast upscaler takes float pictures".into(),
            ));
        }
        let held = vidcut_media::card::held::held(rgb)?;
        self.frames.push((index, pts, held.buffer().clone()));
        if self.frames.len() == FRAMES {
            self.run()
        } else {
            Ok(Vec::new())
        }
    }

    fn finish(&mut self) -> Result<Vec<super::Out>> {
        if self.frames.is_empty() {
            Ok(Vec::new())
        } else {
            self.run()
        }
    }
}

fn upscale(
    frames: &[wgpu::Buffer],
    size: (usize, usize),
    wanted: usize,
    keep_carry: bool,
    (carry, cancelled): (CarrySlot, Arc<AtomicBool>),
    rest: impl FnOnce(Result<Vec<Held>>) + Send + 'static,
) -> Result<Held> {
    let first = with_engine(|e| {
        e.finish();
        let first = e.wanted_first(frames, size, wanted, keep_carry, &carry);
        let Ok(first) = first else {
            e.frame = None;
            e.tiles = None;
            e.groups.get_mut().clear();
            e.lent = None;
            return first;
        };
        let mut outs = vec![None; frames.len()];
        outs[wanted] = Some(first.clone());
        e.pending = Some(Pending {
            cancelled,
            wanted,
            size,
            outs,
            carry,
            rest: Box::new(rest),
        });
        Ok(first)
    })?;
    let _ = std::thread::Builder::new()
        .name("vidcut-upscale-rest".into())
        .spawn(settle);
    Ok(first)
}

pub(crate) fn settle() {
    ENGINE.started(Engine::finish);
}

#[cfg(test)]
mod tests {
    use super::{
        BLOCKS, CarrySlot, Conv, Engine, FEATURES, FRAMES, Net, PACK, PADDED, Shape, bytes,
        carry_bytes, check_fit_for, conv_shader, conv3x3_coop_shader, conv3x3_coop_weights,
        frame_bytes, fusion_coop_shader, last_shader, max_buffer_bytes, plan_bytes, tiles_bytes,
        weights_bytes, wino_shader, work_bytes,
    };
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};
    use vidcut_media::card::held::Held;
    use vidcut_media::compute;

    fn compiles(full: &str) {
        let module = naga::front::wgsl::parse_str(full).unwrap();
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
    }

    #[test]
    fn nanovsr_shaders_compile() {
        compiles(PACK);
        compiles(&last_shader(false));
        compiles(&last_shader(true));
        compiles(&conv_shader(Shape::new(
            PADDED, FEATURES, 3, true, false, false,
        )));
        compiles(&conv_shader(Shape::new(
            2 * FEATURES,
            FEATURES,
            1,
            false,
            true,
            false,
        )));
        compiles(&fusion_coop_shader(16));
        compiles(&fusion_coop_shader(8));
        for (cout, sum, shuffle) in [
            (FEATURES, false, false),
            (FEATURES, true, false),
            (4 * FEATURES, false, true),
            (4 * 32, false, true),
        ] {
            compiles(&wino_shader(cout, true, sum, shuffle));
            compiles(&conv3x3_coop_shader(16, cout, true, sum, shuffle));
            compiles(&conv3x3_coop_shader(8, cout, true, sum, shuffle));
        }
    }

    #[test]
    fn conv3x3_coop_weights_place_tap_first() {
        let mut weights = vec![0f32; 2 * 2 * 9];
        weights[0] = 1.0;
        weights[17] = 2.0;
        weights[22] = 4.0;
        let conv = Conv {
            cin: 2,
            cout: 2,
            weights,
            bias: vec![0.0; 2],
        };
        let laid = conv3x3_coop_weights(&conv);
        assert_eq!(laid.len(), 36);
        assert_eq!(laid[0], 1.0);
        assert_eq!(laid[34], 2.0);
        assert_eq!(laid[17], 4.0);
    }

    #[test]
    fn nanovsr_memory_plan_counts_weights_frames_carry_tiles_and_outputs() {
        assert_eq!(weights_bytes(false, false), 19_424_916);
        assert_eq!(weights_bytes(true, true), 10_958_484);
        assert_eq!(frame_bytes((64, 48), FRAMES), 13_762_592);
        assert_eq!(carry_bytes((64, 48)), 589_824);
        assert_eq!(tiles_bytes((64, 48)), 125_681_776);
        assert_eq!(work_bytes((64, 48), FRAMES), 152_567_952);
        assert_eq!(plan_bytes((64, 48), FRAMES, false, false), 171_992_868);
    }

    #[test]
    fn nanovsr_check_fit_rejects_oversized_buffer_and_insufficient_vram() {
        let size = (960, 540);
        let need = work_bytes(size, FRAMES);
        let max_buf = max_buffer_bytes(size);
        assert_eq!(max_buf, 132_710_400);
        assert_eq!(need, 4_794_643_808);
        assert_eq!(
            check_fit_for(size, need, max_buf, Some(need)).unwrap(),
            need
        );
        assert!(check_fit_for(size, need, max_buf - 1, Some(need)).is_err());
        assert!(check_fit_for(size, need, max_buf, Some(need - 1)).is_err());
    }

    fn zero_conv(cin: usize, cout: usize, size: usize) -> Conv {
        Conv {
            cin,
            cout,
            weights: vec![0.0; cout * cin * size * size],
            bias: vec![0.0; cout],
        }
    }

    fn identity_conv(cin: usize, cout: usize, size: usize, scale: f32) -> Conv {
        let mut c = zero_conv(cin, cout, size);
        let center = (size * size) / 2;
        for i in 0..cin.min(cout) {
            c.weights[(i * cin + i) * size * size + center] = scale;
        }
        c
    }

    fn synthetic_net(with_backward: bool) -> Net {
        let mut forward = vec![identity_conv(FEATURES, FEATURES, 3, 1.0); BLOCKS];
        forward[0] = identity_conv(FEATURES, FEATURES, 3, 0.5);
        let backward = if with_backward {
            let mut b = vec![identity_conv(FEATURES, FEATURES, 3, 1.0); BLOCKS];
            b[0] = identity_conv(FEATURES, FEATURES, 3, 0.25);
            b
        } else {
            vec![zero_conv(FEATURES, FEATURES, 3); BLOCKS]
        };
        let mut fusion = zero_conv(2 * FEATURES, FEATURES, 1);
        for i in 0..FEATURES {
            fusion.weights[i * (2 * FEATURES) + i] = 0.5;
            if with_backward {
                fusion.weights[i * (2 * FEATURES) + FEATURES + i] = 0.5;
            }
        }
        let mut up1 = zero_conv(FEATURES, 4 * FEATURES, 3);
        for c in 0..3 {
            for s in 0..4 {
                up1.weights[((c * 4 + s) * FEATURES + c) * 9 + 4] = 1.0;
            }
        }
        let mut up2 = zero_conv(FEATURES, 4 * 32, 3);
        for c in 0..3 {
            for s in 0..4 {
                up2.weights[((c * 4 + s) * FEATURES + c) * 9 + 4] = 1.0;
            }
        }
        Net {
            extract: identity_conv(3, FEATURES, 3, 0.5),
            forward,
            backward,
            fusion,
            up1,
            up1_alpha: 0.1,
            up2,
            up2_alpha: 0.1,
            last: identity_conv(32, 3, 3, 0.5),
        }
    }

    fn solid_rgb(engine: &Engine, (w, h): (usize, usize), rgb: [f32; 3]) -> wgpu::Buffer {
        let mut px = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h {
            px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 1.0]);
        }
        compute::buffer_with(
            &engine.device,
            "nanovsr-test-in",
            &bytes(&px),
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        )
    }

    fn run_chunk_sync(
        engine: &mut Engine,
        frames: &[wgpu::Buffer],
        size: (usize, usize),
        wanted: usize,
        keep_carry: bool,
        carry: &CarrySlot,
    ) -> Vec<Held> {
        let first = engine
            .wanted_first(frames, size, wanted, keep_carry, carry)
            .unwrap();
        let mut outs = vec![None; frames.len()];
        outs[wanted] = Some(first);
        engine
            .others(&AtomicBool::new(false), wanted, size, &mut outs, carry)
            .unwrap();
        outs.into_iter().map(Option::unwrap).collect()
    }

    fn read_held(held: &Held) -> Vec<f32> {
        let raw = held.read(held.buffer().size() as usize).unwrap();
        raw.as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect()
    }

    #[test]
    #[ignore]
    fn gpu_nanovsr_allocated_buffers_match_memory_plan() {
        let mut engine = Engine::open().unwrap();
        engine.load_net(&synthetic_net(true));
        let net_bytes = engine.net.as_ref().unwrap().gpu_bytes() + engine.none.size();
        assert_eq!(
            net_bytes,
            weights_bytes(engine.wino_coop.is_some(), engine.fusion_coop.is_some())
        );
        let size = (16, 16);
        let inputs: Vec<wgpu::Buffer> = (0..4)
            .map(|i| solid_rgb(&engine, size, [0.1 * (i + 1) as f32, 0.2, 0.3]))
            .collect();
        let carry: CarrySlot = Arc::new(Mutex::new(None));
        let outs = run_chunk_sync(&mut engine, &inputs, size, 0, false, &carry);
        let frame_actual = engine.frame.as_ref().unwrap().gpu_bytes();
        let tiles_actual = engine.tiles.as_ref().unwrap().gpu_bytes();
        let carry_actual = carry.lock().unwrap().as_ref().unwrap().buffer.size();
        let in_actual: u64 = inputs.iter().map(wgpu::Buffer::size).sum();
        let out_actual: u64 = outs.iter().map(|h| h.buffer().size()).sum();
        assert_eq!(frame_actual, frame_bytes(size, 4));
        assert_eq!(tiles_actual, tiles_bytes(size));
        assert_eq!(carry_actual, carry_bytes(size));
        assert_eq!(
            frame_actual + carry_actual + tiles_actual + in_actual + out_actual,
            work_bytes(size, 4)
        );
        assert_eq!(
            net_bytes + frame_actual + carry_actual + tiles_actual + in_actual + out_actual,
            plan_bytes(
                size,
                4,
                engine.wino_coop.is_some(),
                engine.fusion_coop.is_some()
            )
        );
    }

    #[test]
    #[ignore]
    fn gpu_nanovsr_carry_matches_uninterrupted_forward_pass() {
        let mut engine = Engine::open().unwrap();
        engine.load_net(&synthetic_net(false));
        let size = (8, 8);
        let f = [
            solid_rgb(&engine, size, [0.40, 0.10, 0.05]),
            solid_rgb(&engine, size, [0.20, 0.35, 0.10]),
            solid_rgb(&engine, size, [0.10, 0.15, 0.30]),
            solid_rgb(&engine, size, [0.05, 0.10, 0.20]),
        ];
        let full_carry: CarrySlot = Arc::new(Mutex::new(None));
        let full = run_chunk_sync(&mut engine, &f, size, 0, false, &full_carry);

        for wanted_first_chunk in [0usize, 1] {
            let split_carry: CarrySlot = Arc::new(Mutex::new(None));
            let _ = run_chunk_sync(
                &mut engine,
                &f[0..2],
                size,
                wanted_first_chunk,
                false,
                &split_carry,
            );
            let second = run_chunk_sync(&mut engine, &f[2..4], size, 0, true, &split_carry);
            for k in 0..2 {
                let got = read_held(&second[k]);
                let want = read_held(&full[k + 2]);
                let max_err = got
                    .iter()
                    .zip(&want)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    max_err < 1e-3,
                    "wanted={wanted_first_chunk} frame {} max_err={max_err}",
                    k + 2
                );
            }
        }
    }

    #[test]
    #[ignore]
    fn gpu_nanovsr_carry_resets_on_discontinuity_and_isolates_streams() {
        let mut engine = Engine::open().unwrap();
        engine.load_net(&synthetic_net(true));
        let size = (8, 8);
        let a = [
            solid_rgb(&engine, size, [0.50, 0.05, 0.05]),
            solid_rgb(&engine, size, [0.45, 0.05, 0.05]),
            solid_rgb(&engine, size, [0.10, 0.10, 0.10]),
            solid_rgb(&engine, size, [0.10, 0.10, 0.10]),
        ];
        let b = [
            solid_rgb(&engine, size, [0.02, 0.02, 0.02]),
            solid_rgb(&engine, size, [0.02, 0.02, 0.02]),
            solid_rgb(&engine, size, [0.10, 0.10, 0.10]),
            solid_rgb(&engine, size, [0.10, 0.10, 0.10]),
        ];
        let fresh = read_held(
            &run_chunk_sync(
                &mut engine,
                &a[2..4],
                size,
                0,
                false,
                &Arc::new(Mutex::new(None)),
            )[0],
        );

        let carry_a: CarrySlot = Arc::new(Mutex::new(None));
        let carry_b: CarrySlot = Arc::new(Mutex::new(None));
        let _ = run_chunk_sync(&mut engine, &a[0..2], size, 0, false, &carry_a);
        let _ = run_chunk_sync(&mut engine, &b[0..2], size, 0, false, &carry_b);
        let carried_a =
            read_held(&run_chunk_sync(&mut engine, &a[2..4], size, 0, true, &carry_a)[0]);
        let carried_b =
            read_held(&run_chunk_sync(&mut engine, &b[2..4], size, 0, true, &carry_b)[0]);
        let reset_a =
            read_held(&run_chunk_sync(&mut engine, &a[2..4], size, 0, false, &carry_a)[0]);

        assert!(
            carried_a[0] > fresh[0] + 1e-3,
            "carried_a={} fresh={}",
            carried_a[0],
            fresh[0]
        );
        assert!(
            carried_a[0] > carried_b[0] + 1e-3,
            "carried_a={} carried_b={}",
            carried_a[0],
            carried_b[0]
        );
        assert_eq!(reset_a, fresh);
    }
}
