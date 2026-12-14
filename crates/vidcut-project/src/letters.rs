use crate::model::TitlePart;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sprite {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub lift: f32,
    pub travel: f32,
    pub float: bool,
    pub rgba: Vec<[f32; 4]>,
}

impl Sprite {
    pub fn premultiplied(&self) -> Vec<u8> {
        if !self.float {
            return self.rgba.iter().flat_map(|p| eight_bit(*p)).collect();
        }
        self.rgba
            .iter()
            .flat_map(|p| {
                let a = p[3].clamp(0.0, 1.0);
                [p[0] * a, p[1] * a, p[2] * a, a].map(|v| v.clamp(0.0, 1.0))
            })
            .flat_map(f32::to_le_bytes)
            .collect()
    }

    pub fn at(&self, x: i32, y: i32) -> [f32; 4] {
        let (sx, sy) = (x - self.x, y - self.y);
        if sx < 0 || sy < 0 || sx >= self.width as i32 || sy >= self.height as i32 {
            return [0.0; 4];
        }
        self.rgba[sy as usize * self.width as usize + sx as usize]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Letter {
    pub at: usize,
    pub x: [f32; 2],
    pub y: [f32; 2],
    pub rtl: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Letters {
    pub part: TitlePart,
    pub letters: Vec<Letter>,
    pub pivot: [f32; 2],
    pub stretch: f32,
    pub turn: f64,
    pub top: i32,
    pub height: u32,
    pub lift: f32,
    pub travel: f32,
}

pub fn eight_bit(p: [f32; 4]) -> [u8; 4] {
    let a = p[3].clamp(0.0, 1.0);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(p[0] * a), byte(p[1] * a), byte(p[2] * a), byte(a)]
}
