use vidcut_project::export::color::{PictureKind, PictureShare};
use vidcut_project::export::metadata::{PieceMeta, ShownMetas};
use vidcut_project::model::Hdr;

use super::video::VideoPiece;

pub fn picture_share(
    video: &[VideoPiece],
    mut kind: impl FnMut(&VideoPiece) -> PictureKind,
) -> PictureShare {
    let mut share = PictureShare::default();
    for (piece, _) in video.iter().flat_map(VideoPiece::layers) {
        let VideoPiece::Source { frames, .. } = piece else {
            continue;
        };
        let k = kind(piece);
        share.frames += frames;
        match k.hdr {
            Some(Hdr::Pq) => share.pq += frames,
            Some(Hdr::Hlg) => share.hlg += frames,
            None => {}
        }
        if k.depth >= 10 {
            share.deep += frames;
        }
    }
    share
}

pub fn shown_metas(
    video: &[VideoPiece],
    mut meta: impl FnMut(&VideoPiece) -> PieceMeta,
) -> ShownMetas {
    ShownMetas {
        parts: video
            .iter()
            .flat_map(VideoPiece::layers)
            .filter_map(|(p, _)| match p {
                VideoPiece::Source { frames, .. } if *frames > 0 => Some((*frames, meta(p))),
                _ => None,
            })
            .collect(),
        black: video
            .iter()
            .map(|p| match p {
                VideoPiece::Black { frames, .. } | VideoPiece::Generated { frames, .. } => *frames,
                _ => 0,
            })
            .sum(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(media: &str, frames: i64) -> VideoPiece {
        VideoPiece::Source {
            pace: Default::default(),
            media: media.into(),
            path: format!("/{media}.mov").into(),
            origin: 0.0,
            source_frame: 0,
            phase: 0.0,
            per_frame: vidcut_project::time::Rational::ONE,
            frames,
            image: None,
            color_space: Default::default(),
            alpha_mode: Default::default(),
            upscale: Default::default(),
            retime: vidcut_project::model::Retime::Nearest,
            placed: Vec::new(),
            cache: Default::default(),
            excluded: false,
            made: None,
            input_lut: None,
            camera_raw: None,
        }
    }

    #[test]
    fn black_is_not_counted() {
        let video = [
            piece("pq", 30),
            VideoPiece::black(100),
            piece("sdr", 20),
            piece("deep", 10),
        ];
        let s = picture_share(&video, |p| match p {
            VideoPiece::Source { media, .. } if media == "pq" => PictureKind {
                hdr: Some(Hdr::Pq),
                depth: 10,
            },
            VideoPiece::Source { media, .. } if media == "deep" => PictureKind {
                hdr: None,
                depth: 10,
            },
            _ => PictureKind {
                hdr: None,
                depth: 8,
            },
        });
        assert_eq!(
            s,
            PictureShare {
                frames: 60,
                pq: 30,
                hlg: 0,
                deep: 40
            }
        );
    }

    #[test]
    fn black_frames_are_counted_beside_the_pieces() {
        let video = [VideoPiece::black(10), piece("m0", 30), VideoPiece::black(5)];
        let shown = shown_metas(&video, |_| PieceMeta::default());
        assert_eq!(shown.parts, vec![(30, PieceMeta::default())]);
        assert_eq!(shown.black, 15);
    }
}
