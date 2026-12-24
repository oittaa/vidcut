use vidcut_plan::place::{Clearing, Working};
use vidcut_project::model::{KeyOutput, KeyerOutput, Qualifier, QualifierMode};

use super::super::Gpu;
use super::key::{KEY_SLOTS, Spot, matte_refined, qualified_into};
use super::{
    Spare, StoragePool, Texture, Views, draw_step, flag, float_bytes, landed, spare_ready,
};

pub(super) fn keyer_into(
    gpu: &Gpu,
    own: &Texture,
    (scratch, spare, storage): (&[Texture; 2], &mut Spare, &mut StoragePool),
    (clearing, effect, on): (&Clearing, &Working, Option<&wgpu::TextureView>),
    spot: &Spot,
    encoder: &mut wgpu::CommandEncoder,
) {
    let size = own.texture.size();
    let size = (size.width, size.height);
    spare_ready(gpu, spare, size, KEY_SLOTS);
    let Some(matte) = spare.peek(&(size.0, size.1, KEY_SLOTS[0])) else {
        return;
    };
    let q = Qualifier {
        mode: QualifierMode::ThreeD,
        invert: clearing.invert,
        ..Default::default()
    };
    let (count, strokes) = &clearing.strokes;
    qualified_into(
        gpu,
        storage,
        (own, matte),
        (&q, (*count, strokes)),
        (0.0, KeyOutput::default()),
        encoder,
    );
    matte_refined(gpu, matte, (&clearing.finesse, spot), scratch, encoder);
    let source = match clearing.spill {
        Some(([r, g, b], amount)) => {
            let bytes = float_bytes(&[r, g, b, amount, 1.0, 0.0, 0.0, 0.0]);
            let step = (&gpu.blur().key_despill, &bytes[..]);
            draw_step(gpu, step, Views::same(&own.view), &scratch[0].view, encoder);
            &scratch[0]
        }
        None => own,
    };
    let shows = match clearing.output {
        KeyerOutput::FinalComposite => 0.0,
        KeyerOutput::AlphaHighlight => 1.0,
        KeyerOutput::AlphaHighlightBw => 2.0,
    };
    let bytes = float_bytes(&[shows, effect.blend, flag(effect.use_alpha), 0.0]);
    let views = Views {
        second: &matte.view,
        ..Views::with(&source.view, &own.view)
    };
    let step = (&gpu.blur().keyer, &bytes[..]);
    draw_step(gpu, step, views, &scratch[1].view, encoder);
    landed(gpu, own, (&scratch[1], &scratch[0]), on, encoder);
}
