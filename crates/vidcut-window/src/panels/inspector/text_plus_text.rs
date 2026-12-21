use crate::bridge;
use eframe::egui::{self, Pos2, Rect};
use vidcut_commands::{ClipRef, NodeChange, PictureCommand, Request};
use vidcut_project::composition::Frames;
use vidcut_project::letters::Letters;
use vidcut_project::model::{Clip, ClipId, Composition, Project, SheetId, TextPlus, Timed, Tool};
use vidcut_project::rich;

use super::title_text::{Laid, Typing};
use crate::controls::text::line_outline;

#[derive(Debug)]
struct Typed {
    clip: ClipId,
    node: String,
    text: String,
    typing: Typing,
}

#[derive(Debug, Default)]
pub(super) struct TextPlusText {
    typed: Option<Typed>,
}

fn text_of(comp: &Composition, node: &str) -> Option<TextPlus> {
    match &comp.node(node)?.tool {
        Tool::TextPlus(t) => Some(t.as_ref().clone()),
        _ => None,
    }
}

pub(crate) struct TextPlusEnv<'a> {
    pub(crate) project: Option<&'a Project>,
    pub(crate) at: i64,
    pub(crate) fonts: bridge::Fonts,
    pub(crate) nodes: &'a [String],
}

fn text_plus_letters(fonts: &bridge::Fonts, t: &TextPlus, size: (u32, u32)) -> Option<Letters> {
    bridge::ask().text_plus_letters(fonts, t, size)
}

fn text_plus_laid(
    fonts: &bridge::Fonts,
    t: &TextPlus,
    picture: Rect,
    size: (u32, u32),
) -> Option<(Laid, [Pos2; 4])> {
    let letters = text_plus_letters(fonts, t, size)?;
    let frame = (size.0 as f32, size.1 as f32);
    let placed = line_outline(&letters, picture, frame)?;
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

impl crate::panels::inspector::Inspector {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn text_plus_typing(
        &mut self,
        env: TextPlusEnv<'_>,
        sheet_id: &SheetId,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        (clip, comp): (Timed<&Clip>, &Composition),
        size: (u32, u32),
    ) -> Vec<Request> {
        let at = env.at;
        let mut tagged = comp.clone();
        let file = env.project.map_or(at, |p| {
            vidcut_project::text_modifiers::tag_clip_context(&mut tagged, p, &clip);
            Frames::of(p, clip).file(at)
        });
        let sampled = tagged.sampled(
            at as f64,
            file as f64,
            (f64::from(size.0), f64::from(size.1)),
        );
        if self.text_plus.typed.is_none()
            && resp.double_clicked()
            && ui.input(|i| i.pointer.interact_pos()).is_some()
            && let Some(p) = ui.input(|i| i.pointer.interact_pos())
            && let Some(name) = (env.nodes.iter().rev())
                .find(|n| text_of(&sampled, n).is_some())
                .cloned()
        {
            self.start_text_plus_text(&clip, &sampled, &name, Some(p));
        }
        let Some(mut typed) = self.text_plus.typed.take() else {
            return Vec::new();
        };
        let Some(mut t) = text_of(&sampled, &typed.node).filter(|_| typed.clip == clip.id) else {
            self.text_plus.typed = Some(typed);
            return self.stop_text_plus_text(env.project, sheet_id, at);
        };
        t.text = rich::plain(&typed.text);
        let Some((laid, placed)) = text_plus_laid(&env.fonts, &t, picture, size) else {
            self.text_plus.typed = Some(typed);
            return self.stop_text_plus_text(env.project, sheet_id, at);
        };
        let area = Some(resp.rect);
        let (changed, done) = (typed.typing).frame(ui, &typed.text, &laid, placed, area);
        if let Some(x) = changed.clone() {
            typed.text = x;
        }
        self.text_plus.typed = Some(typed);
        if done {
            return self.stop_text_plus_text(env.project, sheet_id, at);
        }
        let shown = match changed {
            Some(x) => {
                t.text = rich::plain(&x);
                text_plus_laid(&env.fonts, &t, picture, size)
            }
            None => Some((laid, placed)),
        };
        if let (Some((laid, placed)), Some(typed)) = (shown, &self.text_plus.typed) {
            typed.typing.paint(ui, &laid, placed, picture);
        }
        Vec::new()
    }

    pub(crate) fn type_text_plus_text(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        at: i64,
        page_clip: Option<(Clip, Composition)>,
        nodes: &[String],
    ) -> Result<Vec<Request>, String> {
        let (clip, comp) = page_clip.ok_or("No clip on the effects page")?;
        let node = (nodes.iter().rev())
            .find(|n| text_of(&comp, n).is_some())
            .cloned()
            .ok_or("No Text+ node is chosen")?;
        let open = (self.text_plus.typed.as_ref())
            .filter(|t| t.clip == clip.id && t.node == node)
            .map(|t| t.text.clone());
        let send = self.stop_text_plus_text(project, sheet_id, at);
        self.start_text_plus_text(&clip, &comp, &node, None);
        if let (Some(text), Some(t)) = (open, self.text_plus.typed.as_mut()) {
            t.text = text;
        }
        Ok(send)
    }

    pub(crate) fn stop_text_plus_text(
        &mut self,
        project: Option<&Project>,
        sheet_id: &SheetId,
        at: i64,
    ) -> Vec<Request> {
        let mut send = Vec::new();
        let Some(typed) = self.text_plus.typed.take() else {
            return send;
        };
        let stored = project
            .and_then(|p| p.clip(sheet_id, typed.clip))
            .and_then(|c| c.clip.picture.as_ref()?.composition.as_ref())
            .and_then(|c| text_of(c, &typed.node));
        let Some(mut last) = stored.map(|t| t.text) else {
            return send;
        };
        for text in typed.typing.passed().into_iter().chain([typed.text]) {
            let text = rich::plain(&text);
            if text == last {
                continue;
            }
            send.push(Request::Picture(PictureCommand::CompSet {
                clip: ClipRef::Id(typed.clip),
                node: typed.node.clone(),
                frame: Some(at),
                change: Box::new(NodeChange {
                    text: Some(text.clone()),
                    ..Default::default()
                }),
            }));
            last = text;
        }
        send
    }

    pub(crate) fn typed_text_plus(&self, comp: &mut Composition, clip: ClipId) {
        let Some(t) = self.text_plus.typed.as_ref().filter(|t| t.clip == clip) else {
            return;
        };
        if let Some(n) = comp.nodes.iter_mut().find(|n| n.name == t.node)
            && let Tool::TextPlus(x) = &mut n.tool
        {
            x.text = rich::plain(&t.text);
        }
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
        self.text_plus.typed = Some(Typed {
            clip: clip.id,
            node: node.to_string(),
            text: rich::escape(&t.text),
            typing: Typing::node(clip.id, node, press),
        });
    }

    pub(crate) fn typing_text_plus_text(&self) -> bool {
        self.text_plus.typed.is_some()
    }

    pub(super) fn text_plus_selection(&self, clip: ClipId, node: &str) -> Option<(usize, usize)> {
        self.text_plus
            .typed
            .as_ref()
            .filter(|t| t.clip == clip && t.node == node)
            .and_then(|t| t.typing.selection())
    }
}
