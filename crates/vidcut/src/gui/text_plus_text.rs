use eframe::egui::{self, Pos2, Rect, vec2};
use serde_json::json;
use vidcut_av::burn::{Arrangement, Letters};
use vidcut_project::composition::Frames;
use vidcut_project::lru::Lru;
use vidcut_project::model::{Clip, Composition, TextPlus, Tool};
use vidcut_project::rich;

use super::title_text::{Laid, Typing};
use super::workspace::Workspace;

const LETTERS_KEPT: usize = 8;

#[derive(Debug)]
struct Typed {
    clip: String,
    node: String,
    text: String,
    typing: Typing,
}

#[derive(Debug, Default)]
pub(super) struct TextPlusText {
    typed: Option<Typed>,
    letters: Lru<(u64, Arrangement), Option<Letters>, LETTERS_KEPT>,
}

fn outline(letters: &Letters, picture: Rect, (w, h): (f32, f32)) -> Option<[Pos2; 4]> {
    let scale = vec2(picture.width() / w, picture.height() / h);
    let on = |[x, y]: [f32; 2]| picture.min + vec2(x * scale.x, y * scale.y);
    let spread =
        |b: Option<(f32, f32)>, v: f32| Some(b.map_or((v, v), |(a, z)| (a.min(v), z.max(v))));
    let (x0, x1) = letters
        .letters
        .iter()
        .flat_map(|l| l.x)
        .fold(None, spread)?;
    let (y0, y1) = letters
        .letters
        .iter()
        .flat_map(|l| l.y)
        .fold(None, spread)?;
    let pivot = on(letters.pivot);
    let (sin, cos) = (letters.turn.to_radians() as f32).sin_cos();
    let turned = |p: Pos2| {
        let d = p - pivot;
        pivot + vec2(d.x * cos + d.y * sin, -d.x * sin + d.y * cos)
    };
    Some([[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(|p| turned(on(p))))
}

fn text_of(comp: &Composition, node: &str) -> Option<TextPlus> {
    match &comp.node(node)?.tool {
        Tool::TextPlus(t) => Some(t.as_ref().clone()),
        _ => None,
    }
}

impl Workspace {
    fn text_plus_letters(&mut self, t: &TextPlus, size: (u32, u32)) -> Option<Letters> {
        let fonts = self.fonts();
        let key = (fonts.id(), Arrangement::of(t, size));
        let kept = &mut self.effects_page.text.letters;
        if let Some(l) = kept.get(&key) {
            return l.clone();
        }
        let made = vidcut_av::burn::text_plus_letters(&fonts, &key.1);
        kept.insert(key, made.clone());
        made
    }

    pub(super) fn typed_text_plus(&self, comp: &mut Composition, clip: &str) {
        let Some(t) = self
            .effects_page
            .text
            .typed
            .as_ref()
            .filter(|t| t.clip == clip)
        else {
            return;
        };
        if let Some(n) = comp.nodes.iter_mut().find(|n| n.name == t.node)
            && let Tool::TextPlus(x) = &mut n.tool
        {
            x.text = rich::plain(&t.text);
        }
    }

    pub(super) fn text_plus_typing(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        (clip, comp): (&Clip, &Composition),
        size: (u32, u32),
    ) {
        let at = self.page_at();
        let mut tagged = comp.clone();
        let file = self.project_shared().map_or(at, |p| {
            vidcut_project::text_modifiers::tag_clip_context(&mut tagged, &p, clip);
            Frames::of(&p, clip).file(at)
        });
        let sampled = tagged.sampled(
            at as f64,
            file as f64,
            (f64::from(size.0), f64::from(size.1)),
        );
        if self.effects_page.text.typed.is_none()
            && resp.double_clicked()
            && let Some(p) = ui.input(|i| i.pointer.interact_pos())
            && let Some(name) = (self.effects_page.nodes.iter().rev())
                .find(|n| text_of(&sampled, n).is_some())
                .cloned()
        {
            self.start_text_plus_text(clip, &sampled, &name, Some(p));
        }
        let Some(mut typed) = self.effects_page.text.typed.take() else {
            return;
        };
        let Some(mut t) = text_of(&sampled, &typed.node).filter(|_| typed.clip == clip.id) else {
            self.effects_page.text.typed = Some(typed);
            self.stop_text_plus_text();
            return;
        };
        t.text = rich::plain(&typed.text);
        let Some((laid, placed)) = self.text_plus_laid(&t, picture, size) else {
            self.effects_page.text.typed = Some(typed);
            self.stop_text_plus_text();
            return;
        };
        let area = Some(resp.rect);
        let (changed, done) = (typed.typing).frame(ui, &typed.text, &laid, placed, area);
        if let Some(x) = changed.clone() {
            typed.text = x;
        }
        self.effects_page.text.typed = Some(typed);
        if done {
            self.stop_text_plus_text();
            return;
        }
        let shown = match changed {
            Some(x) => {
                t.text = rich::plain(&x);
                self.text_plus_laid(&t, picture, size)
            }
            None => Some((laid, placed)),
        };
        if let (Some((laid, placed)), Some(typed)) = (shown, &self.effects_page.text.typed) {
            typed.typing.paint(ui, &laid, placed, picture);
        }
    }

    fn text_plus_laid(
        &mut self,
        t: &TextPlus,
        picture: Rect,
        size: (u32, u32),
    ) -> Option<(Laid, [Pos2; 4])> {
        let letters = self.text_plus_letters(t, size)?;
        let frame = (size.0 as f32, size.1 as f32);
        let placed = outline(&letters, picture, frame)?;
        let home = [placed[0], placed[3]];
        let laid = Laid::new(
            std::slice::from_ref(&letters),
            picture,
            frame,
            |_| 0.0,
            home,
        );
        Some((laid, placed))
    }

    fn start_text_plus_text(
        &mut self,
        clip: &Clip,
        comp: &Composition,
        node: &str,
        press: Option<Pos2>,
    ) {
        let Some(t) = text_of(comp, node) else {
            return;
        };
        self.effects_page.text.typed = Some(Typed {
            clip: clip.id.clone(),
            node: node.to_string(),
            text: rich::escape(&t.text),
            typing: Typing::node(&format!("{}/{node}", clip.id), press),
        });
    }

    pub(super) fn type_text_plus_text(&mut self) -> Result<(), String> {
        let (clip, comp) = self.page_clip().ok_or("No clip on the effects page")?;
        let node = (self.effects_page.nodes.iter().rev())
            .find(|n| text_of(&comp, n).is_some())
            .cloned()
            .ok_or("No Text+ node is chosen")?;
        let open = (self.effects_page.text.typed.as_ref())
            .filter(|t| t.clip == clip.id && t.node == node)
            .map(|t| t.text.clone());
        self.stop_text_plus_text();
        self.start_text_plus_text(&clip, &comp, &node, None);
        if let (Some(text), Some(t)) = (open, self.effects_page.text.typed.as_mut()) {
            t.text = text;
        }
        Ok(())
    }

    pub(super) fn stop_text_plus_text(&mut self) {
        let Some(typed) = self.effects_page.text.typed.take() else {
            return;
        };
        let stored = self
            .project()
            .and_then(|p| p.clip(&typed.clip))
            .and_then(|c| c.picture.as_ref()?.composition.as_ref())
            .and_then(|c| text_of(c, &typed.node));
        let Some(mut last) = stored.map(|t| t.text) else {
            return;
        };
        let frame = self.page_at();
        for text in typed.typing.passed().into_iter().chain([typed.text]) {
            let text = rich::plain(&text);
            if text == last {
                continue;
            }
            let params =
                json!({ "clip": typed.clip, "node": typed.node, "frame": frame, "text": text });
            self.send("comp.set", params);
            last = text;
        }
    }

    pub(super) fn typing_text_plus_text(&self) -> bool {
        self.effects_page.text.typed.is_some()
    }

    pub(super) fn text_plus_selection(&self, clip: &str, node: &str) -> Option<(usize, usize)> {
        self.effects_page
            .text
            .typed
            .as_ref()
            .filter(|t| t.clip == clip && t.node == node)
            .and_then(|t| t.typing.selection())
    }
}
