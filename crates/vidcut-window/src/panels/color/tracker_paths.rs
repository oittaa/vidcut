use std::time::Instant;
use vidcut_project::model::SheetId;

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, vec2};
use vidcut_commands::{ClipRef, MotionSet, PathTool, PictureCommand, Request};
use vidcut_project::model::{Clip, ClipId, Composition, MotionPath, PathBend};
use vidcut_project::motion;

use crate::frame::workspace::Workspace;

const NEAR: f32 = 6.0;
const BEND: f32 = 3.5;
const DOT: f32 = 3.0;
const SHOWN: f32 = 24.0;
const SETTLE: f64 = 2.0;
const PICKED: Color32 = Color32::from_rgb(230, 60, 60);
const CHOSEN: Color32 = Color32::from_rgb(240, 220, 40);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PathPick {
    clip: ClipId,
    node: String,
    pattern: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PathPoint {
    Bend(usize),
    Frame(i64),
}

#[derive(Debug, Clone, Copy)]
enum Moving {
    Bend(usize, [f64; 2]),
    Frame(i64, [f64; 2]),
}

pub(crate) struct Bending {
    pick: PathPick,
    path: MotionPath,
    moving: Moving,
    start: [f64; 2],
    now: [f64; 2],
    sent: Option<(u64, Instant)>,
}

impl Bending {
    fn moved_to(&self) -> [f64; 2] {
        let from = match self.moving {
            Moving::Bend(_, c) | Moving::Frame(_, c) => c,
        };
        [0, 1].map(|i| from[i] + self.now[i] - self.start[i])
    }

    fn shown(&self) -> MotionPath {
        let mut path = self.path.clone();
        match self.moving {
            Moving::Bend(i, _) => {
                if let Some(b) = path.bends.get_mut(i) {
                    b.center = self.moved_to();
                }
            }
            Moving::Frame(f, _) => {
                let put = path.moved(f, self.moved_to());
                path.samples = std::sync::Arc::new(motion::put(&path.samples, &put));
                path.tidy();
            }
        }
        path
    }
}

#[derive(Debug, Clone, Copy)]
struct Seg {
    from: [f64; 2],
    to: [f64; 2],
    after: i64,
    before: i64,
    gap: bool,
    at: usize,
}

fn segs(path: &MotionPath) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut k = 0;
    for w in path.samples.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        while path.bends.get(k).is_some_and(|x| x.after < a.frame) {
            k += 1;
        }
        let first = k;
        let mut points = vec![a.center];
        while let Some(x) = path.bends.get(k).filter(|x| x.after == a.frame) {
            points.push(x.center);
            k += 1;
        }
        points.push(b.center);
        let gap = path.is_gap(a.frame, b.frame);
        for (i, p) in points.windows(2).enumerate() {
            out.push(Seg {
                from: p[0],
                to: p[1],
                after: a.frame,
                before: b.frame,
                gap,
                at: first + i,
            });
        }
    }
    out
}

fn off_line(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(f32::EPSILON)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

struct Hit {
    pick: PathPick,
    path: MotionPath,
    seg: Option<Seg>,
    point: Option<PathPoint>,
}

impl Workspace {
    pub(crate) fn pick_path(&mut self, k: u32) -> Result<(), String> {
        if k == 0 {
            self.color.set_path_pick(None);
            return Ok(());
        }
        let p = self.project_shared().ok_or("Open a project first")?;
        let clip = (self.effects_clip())
            .and_then(|id| p.clip(&p.open_sheet(), id))
            .ok_or("There is no clip at the playhead")?;
        let node = (self.color.picked())
            .ok_or("Select a tracker first")?
            .to_string();
        let comp = crate::pages::effects_page::stored_composition(&clip);
        let t = (comp.node(&node).and_then(|n| n.tool.tracker()))
            .ok_or_else(|| format!("{node} is not a tracker"))?;
        let pattern = (k as usize).checked_sub(1).and_then(|i| t.patterns.get(i));
        if pattern.is_none_or(|x| x.path.is_none()) {
            return Err(format!("pattern {k} of {node} has no motion path"));
        }
        self.color.set_path_pick(Some(PathPick {
            clip: clip.id,
            node,
            pattern: k as usize - 1,
        }));
        Ok(())
    }

    pub(crate) fn picked_path(&self) -> Option<u32> {
        let pick = self.color.path_pick.as_ref()?;
        let shown = self.effects_clip().is_some_and(|c| c == pick.clip);
        let active = self.color.picked() == Some(pick.node.as_str());
        (shown && active).then(|| pick.pattern as u32 + 1)
    }

    pub(crate) fn tracker_paths(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        picture: Rect,
        (clip, comp): (&Clip, &Composition),
    ) {
        let rev = self.project().map_or(0, |p| p.rev);
        if let Some((at, since)) = self.color.bending.as_ref().and_then(|b| b.sent)
            && (at != rev || since.elapsed().as_secs_f64() > SETTLE)
        {
            self.color.bending = None;
        }
        let size = picture.size();
        let screen = |[x, y]: [f64; 2]| picture.min + vec2(x as f32 * size.x, y as f32 * size.y);
        let place = |p: Pos2| {
            let d = p - picture.min;
            [f64::from(d.x / size.x), f64::from(d.y / size.y)]
        };
        let painter = ui.painter_at(resp.rect);
        let picked = self.color.path_pick_on(clip.id);
        let paths = self.color.shown_paths(clip, comp);
        let hover = ui.input(|i| i.pointer.hover_pos());
        for (pick, path) in &paths {
            let on = picked.as_ref() == Some(pick);
            for s in segs(path) {
                let color = match on && !s.gap {
                    true => PICKED,
                    false => Color32::from_white_alpha(170),
                };
                painter.line_segment([screen(s.from), screen(s.to)], Stroke::new(1.0, color));
            }
            if !on {
                continue;
            }
            if self.color.path_points_on.as_ref() != Some(path) {
                self.color.path_points.clear();
            }
            let square = |at: [f64; 2], color: Color32| {
                let r = Rect::from_center_size(screen(at), vec2(2.0 * BEND, 2.0 * BEND));
                painter.rect_filled(r, CornerRadius::ZERO, color);
            };
            for (i, b) in path.bends.iter().enumerate() {
                let color = match self.color.path_points.contains(&PathPoint::Bend(i)) {
                    true => CHOSEN,
                    false => PICKED,
                };
                square(b.center, color);
            }
            for p in &self.color.path_points {
                if let PathPoint::Frame(f) = *p
                    && let Some(a) = path.area_at(f as f64)
                {
                    square(a.center, CHOSEN);
                }
            }
            let near = hover.and_then(|h| Some((h, nearest_point(path, h, &screen)?.1)));
            if let Some((_, at)) = near.filter(|(h, at)| at.distance(*h) <= SHOWN) {
                painter.circle_filled(at, DOT, Color32::WHITE);
            }
        }
        if self.color.box_held() {
            return;
        }
        let open = |name: &str| !comp.node(name).is_some_and(|n| n.locked);
        let hit_at = |press: Pos2| -> Option<Hit> {
            let mut order: Vec<&(PathPick, MotionPath)> = paths.iter().collect();
            order.sort_by_key(|(pick, _)| picked.as_ref() != Some(pick));
            order
                .into_iter()
                .filter(|(pick, _)| open(&pick.node))
                .find_map(|(pick, path)| {
                    let on = picked.as_ref() == Some(pick);
                    let bend = (path.bends.iter())
                        .position(|b| screen(b.center).distance(press) <= NEAR)
                        .map(PathPoint::Bend);
                    let key = || key_near(path, press, &screen).map(PathPoint::Frame);
                    let point = on.then(|| bend.or_else(key)).flatten();
                    let seg = (segs(path).into_iter())
                        .filter(|s| on || !s.gap)
                        .map(|s| (off_line(press, screen(s.from), screen(s.to)), s))
                        .filter(|(d, _)| *d <= NEAR)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, s)| s);
                    (point.is_some() || seg.is_some()).then(|| Hit {
                        pick: pick.clone(),
                        path: path.clone(),
                        seg,
                        point,
                    })
                })
        };
        if resp.clicked()
            && let Some(press) = ui.input(|i| i.pointer.interact_pos())
        {
            match hit_at(press) {
                Some(Hit {
                    point: Some(i),
                    path,
                    ..
                }) => {
                    let more = ui.input(|i| {
                        (i.events.iter().rev())
                            .find_map(|e| match e {
                                egui::Event::PointerButton {
                                    button: egui::PointerButton::Primary,
                                    pressed: false,
                                    modifiers,
                                    ..
                                } => Some(modifiers.command),
                                _ => None,
                            })
                            .unwrap_or(i.modifiers.command)
                    });
                    let points = &mut self.color.path_points;
                    match points.iter().position(|p| *p == i) {
                        Some(at) if more => {
                            points.remove(at);
                        }
                        None if more => points.push(i),
                        _ => *points = vec![i],
                    }
                    self.color.path_points_on = Some(path);
                }
                Some(hit) if picked.as_ref() == Some(&hit.pick) => {
                    self.color.path_points.clear();
                    if let Some(cmd) = self.inserted(&hit, place(press)) {
                        self.send_request(Request::Picture(PictureCommand::MotionSet(cmd)));
                    }
                }
                Some(hit) => self.color.set_path_pick(Some(hit.pick)),
                None => self.color.set_path_pick(None),
            }
        }
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Some(hit) = hit_at(press)
        {
            if picked.as_ref() != Some(&hit.pick) {
                self.color.set_path_pick(Some(hit.pick));
                return;
            }
            let start = place(press);
            let moving = match (hit.point, hit.seg) {
                (Some(PathPoint::Bend(i)), _) => {
                    Some((Moving::Bend(i, hit.path.bends[i].center), hit.path.clone()))
                }
                (_, Some(s)) => self.grabbed(&hit.path, s, press, &screen).or_else(|| {
                    let mut path = hit.path.clone();
                    let i = self.color.bend_into(&mut path, s, start)?;
                    self.color.path_points.clear();
                    Some((Moving::Bend(i, start), path))
                }),
                (_, None) => None,
            };
            if let Some((moving, path)) = moving {
                self.color.bending = Some(Bending {
                    pick: hit.pick,
                    path,
                    moving,
                    start,
                    now: start,
                    sent: None,
                });
            }
        }
        let Some(b) =
            (self.color.bending.as_mut()).filter(|b| b.sent.is_none() && b.pick.clip == clip.id)
        else {
            return;
        };
        if resp.dragged()
            && let Some(to) = ui.input(|i| i.pointer.interact_pos())
        {
            b.now = place(to);
        }
        if !resp.drag_stopped() {
            return;
        }
        b.sent = Some((rev, Instant::now()));
        let mut cmd = MotionSet::new(ClipRef::Id(b.pick.clip), b.pick.node.clone());
        cmd.pattern = Some(b.pick.pattern as u32 + 1);
        let shown = b.shown();
        match b.moving {
            Moving::Bend(..) => cmd.bends = Some(shown.bends),
            Moving::Frame(f, _) => cmd.samples = Some(b.path.moved(f, b.moved_to())),
        }
        self.send_request(Request::Picture(PictureCommand::MotionSet(cmd)));
    }

    fn grabbed(
        &self,
        path: &MotionPath,
        s: Seg,
        press: Pos2,
        screen: &dyn Fn([f64; 2]) -> Pos2,
    ) -> Option<(Moving, MotionPath)> {
        let (f, at) = nearest_on(path, s, press, screen)?;
        let center = path.area_at(f as f64)?.center;
        let near = !s.gap || at.distance(press) <= NEAR;
        near.then(|| (Moving::Frame(f, center), path.clone()))
    }

    fn inserted(&self, hit: &Hit, at: [f64; 2]) -> Option<MotionSet> {
        let s = hit.seg.filter(|_| hit.point.is_none())?;
        let mut path = hit.path.clone();
        self.color.bend_into(&mut path, s, at)?;
        let mut cmd = MotionSet::new(ClipRef::Id(hit.pick.clip), hit.pick.node.clone());
        cmd.pattern = Some(hit.pick.pattern as u32 + 1);
        cmd.bends = Some(path.bends);
        Some(cmd)
    }

    pub(crate) fn delete_path_points(&mut self, sheet_id: &SheetId) -> bool {
        if self.color.path_points.is_empty() || self.picked_path().is_none() {
            return false;
        }
        let gone = std::mem::take(&mut self.color.path_points);
        let (Some(pick), Some(p)) = (self.color.path_pick.clone(), self.project_shared()) else {
            return false;
        };
        let Some(clip) = p.clip(sheet_id, pick.clip) else {
            return false;
        };
        let comp = crate::pages::effects_page::stored_composition(&clip);
        if comp.node(&pick.node).is_some_and(|n| n.locked) {
            return true;
        }
        let paths = self.color.shown_paths(&clip, &comp);
        let Some((_, path)) = paths.into_iter().find(|(k, _)| *k == pick) else {
            return false;
        };
        if self.color.path_points_on.as_ref() != Some(&path) {
            return true;
        }
        let bends: Vec<PathBend> = (path.bends.iter().enumerate())
            .filter(|(i, _)| !gone.contains(&PathPoint::Bend(*i)))
            .map(|(_, b)| *b)
            .collect();
        let keys: Vec<i64> = (gone.iter())
            .filter_map(|p| match *p {
                PathPoint::Frame(f) => Some(f).filter(|f| path.inner_point(*f)),
                PathPoint::Bend(_) => None,
            })
            .collect();
        let cut = bends.len() != path.bends.len();
        if !cut && keys.is_empty() {
            return true;
        }
        let mut cmd = MotionSet::new(ClipRef::Id(pick.clip), pick.node);
        cmd.pattern = Some(pick.pattern as u32 + 1);
        if cut {
            cmd.bends = Some(bends);
        }
        if !keys.is_empty() {
            cmd.remove = Some(keys);
        }
        self.send_request(Request::Picture(PictureCommand::MotionSet(cmd)));
        true
    }

    pub(crate) fn path_tools(&mut self, sheet_id: &SheetId, ui: &mut egui::Ui, clip: &Clip) {
        if self.color.path_pick_on(clip.id).is_none() {
            return;
        }
        let tools = [
            (
                PathTool::InsertAndModify,
                egui_phosphor::regular::PEN_NIB,
                "Insert and Modify",
            ),
            (
                PathTool::ModifyOnly,
                egui_phosphor::regular::CURSOR,
                "Modify Only",
            ),
        ];
        for (tool, glyph, name) in tools {
            let on = self.color.path_tool == tool;
            let label = RichText::new(glyph).size(16.0);
            if ui.selectable_label(on, label).on_hover_text(name).clicked() {
                self.color.path_tool = tool;
            }
        }
        let any = !self.color.path_points.is_empty() && self.picked_path().is_some();
        let label = RichText::new(egui_phosphor::regular::TRASH).size(16.0);
        let delete = egui::Button::selectable(false, label);
        if (ui.add_enabled(any, delete))
            .on_hover_text("Delete Points")
            .on_disabled_hover_text("Delete Points")
            .clicked()
        {
            self.delete_path_points(sheet_id);
        }
    }
}

fn nearest_on(
    path: &MotionPath,
    s: Seg,
    press: Pos2,
    screen: &dyn Fn([f64; 2]) -> Pos2,
) -> Option<(i64, Pos2)> {
    let frames: Vec<i64> = match s.gap {
        true => vec![s.after, s.before],
        false => (s.after..=s.before).collect(),
    };
    let at = |f: i64| Some((f, screen(path.area_at(f as f64)?.center)));
    let points = frames.into_iter().filter_map(at);
    points.min_by(|a, b| a.1.distance(press).total_cmp(&b.1.distance(press)))
}

fn key_near(path: &MotionPath, press: Pos2, screen: &dyn Fn([f64; 2]) -> Pos2) -> Option<i64> {
    let (f, at) = nearest_point(path, press, screen)?;
    (at.distance(press) <= NEAR && path.inner_point(f)).then_some(f)
}

fn nearest_point(
    path: &MotionPath,
    hover: Pos2,
    screen: &dyn Fn([f64; 2]) -> Pos2,
) -> Option<(i64, Pos2)> {
    let seg = (segs(path).into_iter()).filter(|s| !s.gap).min_by(|a, b| {
        let d = |s: &Seg| off_line(hover, screen(s.from), screen(s.to));
        d(a).total_cmp(&d(b))
    })?;
    nearest_on(path, seg, hover, screen)
}

impl crate::pages::effects_page::EffectsPage {
    fn set_path_pick(&mut self, pick: Option<PathPick>) {
        if self.path_pick != pick {
            self.path_points.clear();
        }
        self.path_pick = pick;
    }

    fn path_pick_on(&self, clip: ClipId) -> Option<PathPick> {
        (self.path_pick.clone()).filter(|p| p.clip == clip)
    }

    fn shown_paths(&self, clip: &Clip, comp: &Composition) -> Vec<(PathPick, MotionPath)> {
        let mut out = Vec::new();
        for name in &self.nodes {
            let Some(t) = comp.node(name).and_then(|n| n.tool.tracker()) else {
                continue;
            };
            for (k, pattern) in t.patterns.iter().enumerate() {
                let Some(path) = &pattern.path else {
                    continue;
                };
                let pick = PathPick {
                    clip: clip.id,
                    node: name.clone(),
                    pattern: k,
                };
                let held = (self.bending.as_ref()).filter(|b| b.pick == pick);
                let path = held.map_or_else(|| path.clone(), Bending::shown);
                out.push((pick, path));
            }
        }
        out
    }

    fn bend_into(&self, path: &mut MotionPath, s: Seg, at: [f64; 2]) -> Option<usize> {
        if !s.gap || self.path_tool != PathTool::InsertAndModify {
            return None;
        }
        let bend = PathBend {
            after: s.after,
            before: s.before,
            center: at,
        };
        path.bends.insert(s.at, bend);
        Some(s.at)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use vidcut_project::model::{MotionPath, PathBend, PathSample};

    fn sample(frame: i64, center: [f64; 2]) -> PathSample {
        PathSample {
            frame,
            center,
            size: [0.1, 0.1],
            rotation: 0.0,
        }
    }

    #[test]
    fn a_bend_splits_its_gap_into_two_lines() {
        let path = MotionPath {
            subject: None,
            tracked: false,
            samples: Arc::new(vec![
                sample(0, [0.0, 0.0]),
                sample(10, [0.6, 0.0]),
                sample(11, [0.7, 0.0]),
            ]),
            tracks: Vec::new(),
            bends: vec![PathBend {
                after: 0,
                before: 10,
                center: [0.3, 0.4],
            }],
        };
        let lines: Vec<([f64; 2], [f64; 2], bool, usize)> = (super::segs(&path).iter())
            .map(|s| (s.from, s.to, s.gap, s.at))
            .collect();
        assert_eq!(
            lines,
            [
                ([0.0, 0.0], [0.3, 0.4], true, 0),
                ([0.3, 0.4], [0.6, 0.0], true, 1),
                ([0.6, 0.0], [0.7, 0.0], false, 1),
            ]
        );
    }
}
