use eframe::egui::{self, Pos2, Rect, Vec2, ViewportId};
use vidcut_project::model::SheetId;

use vidcut_commands::{Page, Request, WindowCommand};

use crate::bridge;
use crate::bridge::Screens;
use crate::frame::window::Separate;
use crate::frame::workspace::Workspace;
use crate::pages::edit_page::{EditLeft, EditPage};

const ULTRA_WIDE: f32 = 2.0;

pub(crate) const SECOND: Separate = Separate {
    title: "Second Screen",
    file: "window-second-screen.json",
    size: [1280.0, 720.0],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Whole,
    Timeline,
    Primary,
    Secondary,
    SecondaryViewers,
}

impl Screen {
    pub(crate) fn has_viewers(self) -> bool {
        matches!(self, Self::Whole | Self::Primary | Self::SecondaryViewers)
    }

    pub(crate) fn has_pool(self) -> bool {
        matches!(self, Self::Secondary | Self::SecondaryViewers)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Browsers {
    pub(crate) media: bool,
    pub(crate) effects: bool,
    pub(crate) index: bool,
}

impl Default for Browsers {
    fn default() -> Self {
        Self {
            media: true,
            effects: true,
            index: true,
        }
    }
}

impl Browsers {
    pub(crate) fn get(mut self, left: EditLeft) -> bool {
        *self.slot(left)
    }

    pub(crate) fn slot(&mut self, left: EditLeft) -> &mut bool {
        match left {
            EditLeft::Media => &mut self.media,
            EditLeft::Effects => &mut self.effects,
            EditLeft::Index => &mut self.index,
        }
    }
}

impl EditPage {
    pub(crate) fn screens(&self) -> (Screen, Option<Screen>) {
        match (self.dual, self.full_timeline) {
            (false, _) => (Screen::Whole, None),
            (true, false) => (Screen::Primary, Some(Screen::Secondary)),
            (true, true) => (Screen::Timeline, Some(Screen::SecondaryViewers)),
        }
    }

    pub(crate) fn visible(&self, left: EditLeft) -> bool {
        match self.dual {
            true => self.second.get(left),
            false => self.shows(left),
        }
    }
}

pub(crate) fn split(ctx: &egui::Context) -> bool {
    ctx.input_for(ViewportId::ROOT, |i| i.viewport().monitor_size)
        .is_some_and(|m| m.x > m.y * ULTRA_WIDE)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Map {
    scale: f32,
    offset: Vec2,
}

impl Map {
    pub(crate) fn to_root(ctx: &egui::Context) -> Option<Self> {
        let (here, ppp) = ctx.input(|i| (i.viewport().inner_rect, i.pixels_per_point));
        let (root, root_ppp) = ctx.input_for(ViewportId::ROOT, |i| {
            (i.viewport().inner_rect, i.pixels_per_point)
        });
        let scale = ppp / root_ppp;
        Some(Self {
            scale,
            offset: here?.min.to_vec2() * scale - root?.min.to_vec2(),
        })
    }

    fn pos(self, p: Pos2) -> Pos2 {
        (p.to_vec2() * self.scale + self.offset).to_pos2()
    }

    fn rect(self, r: Rect) -> Rect {
        Rect::from_min_max(self.pos(r.min), self.pos(r.max))
    }
}

#[derive(Clone, Default)]
struct Pointer(Vec<egui::Event>);

fn pointer_id() -> egui::Id {
    egui::Id::unique("vidcut-forwarded-pointer")
}

pub(crate) struct Display {
    pub(crate) name: String,
    rect: Rect,
}

pub(crate) fn displays() -> Vec<Display> {
    let mut found: Vec<Display> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let all = native::displays();
    for (name, rect) in &all {
        let same = seen.iter().filter(|n| *n == name).count();
        seen.push(name.clone());
        let name = match all.iter().filter(|(n, _)| n == name).count() {
            1 => name.clone(),
            _ => format!("{name} {}", same + 1),
        };
        found.push(Display { name, rect: *rect });
    }
    found
}

fn window_rect(ctx: &egui::Context, id: ViewportId) -> Option<Rect> {
    let zoom = ctx.zoom_factor();
    ctx.input_for(id, |i| {
        let scale = if native::PHYSICAL {
            i.pixels_per_point
        } else {
            zoom
        };
        let r = i.viewport().outer_rect?;
        Some(Rect::from_min_max(
            (r.min.to_vec2() * scale).to_pos2(),
            (r.max.to_vec2() * scale).to_pos2(),
        ))
    })
}

fn move_window(ctx: &egui::Context, id: ViewportId, to: &Display) {
    let zoom = ctx.zoom_factor();
    let (scale, now) = ctx.input_for(id, |i| {
        let scale = if native::PHYSICAL {
            i.pixels_per_point
        } else {
            zoom
        };
        (scale, place(i.viewport()))
    });
    if let Some(now) = now {
        let at = (to.rect.min.to_vec2() / scale).to_pos2();
        move_to(ctx, id, Place { at, ..now });
    }
}

pub(crate) fn take_pointer(ctx: &egui::Context, raw: &mut egui::RawInput) {
    if raw.viewport_id != ViewportId::ROOT {
        return;
    }
    if let Some(p) = ctx.data_mut(|d| d.remove_temp::<Pointer>(pointer_id())) {
        raw.events.extend(p.0);
    }
}

#[derive(Debug, Clone, Copy)]
struct Place {
    at: Pos2,
    size: Vec2,
    maximized: bool,
}

fn place(info: &egui::ViewportInfo) -> Option<Place> {
    Some(Place {
        at: info.outer_rect?.min,
        size: info.inner_rect?.size(),
        maximized: info.maximized == Some(true),
    })
}

fn move_to(ctx: &egui::Context, id: ViewportId, p: Place) {
    use egui::ViewportCommand as C;
    ctx.send_viewport_cmd_to(id, C::Maximized(false));
    ctx.send_viewport_cmd_to(id, C::OuterPosition(p.at));
    ctx.send_viewport_cmd_to(id, C::InnerSize(p.size));
    if p.maximized {
        ctx.send_viewport_cmd_to(id, C::Maximized(true));
    }
}

fn second_id() -> ViewportId {
    ViewportId::from_hash_of(SECOND.title)
}

fn swap_windows(ctx: &egui::Context) {
    let root = ctx.input_for(ViewportId::ROOT, |i| place(i.viewport()));
    let second = ctx.input_for(second_id(), |i| place(i.viewport()));
    if let (Some(a), Some(b)) = (root, second) {
        move_to(ctx, ViewportId::ROOT, b);
        move_to(ctx, second_id(), a);
    }
}

impl Workspace {
    pub(crate) fn set_screens(&mut self, s: Screens, ctx: &egui::Context) -> Result<(), String> {
        if self.desk.page != Page::Edit {
            return Err("Dual Screen and Full Screen Timeline are on the Edit page".into());
        }
        let page = self.pages.edit;
        let dual = s.dual.unwrap_or(page.dual);
        let timeline = s.timeline.unwrap_or(page.full_timeline);
        if timeline && !dual {
            return Err("Full Screen Timeline needs Dual Screen".into());
        }
        if timeline && s.display.is_some() {
            return Err("Primary Display is off while Full Screen Timeline is on".into());
        }
        let to = match &s.display {
            Some(name) => Some(self.find_display(name)?),
            None => None,
        };
        let windows = page.dual && dual && !split(ctx);
        self.pages.edit.dual = dual;
        self.pages.edit.full_timeline = timeline;
        let Some(to) = to else {
            return Ok(());
        };
        let on = |id| window_rect(ctx, id).is_some_and(|r| to.rect.contains(r.center()));
        if windows && on(second_id()) {
            swap_windows(ctx);
        } else if !on(ViewportId::ROOT) {
            move_window(ctx, ViewportId::ROOT, &to);
        }
        self.pages.primary_display = Some(to.name);
        Ok(())
    }

    fn find_display(&self, name: &str) -> Result<Display, String> {
        let all = displays();
        let names: Vec<String> = all.iter().map(|d| format!("{:?}", d.name)).collect();
        match all.into_iter().find(|d| d.name == name) {
            Some(d) => Ok(d),
            None if names.is_empty() => Err("This system lists no displays".into()),
            None => Err(format!(
                "There is no display {name:?}. The displays are {}",
                names.join(", ")
            )),
        }
    }

    pub(crate) fn workspace_menu(&mut self, ui: &mut egui::Ui) {
        let edit = self.desk.page == Page::Edit;
        let page = self.pages.edit;
        let mut single = !page.source;
        let item = egui::Checkbox::new(&mut single, "Single Viewer Mode");
        if ui.add_enabled(edit, item).clicked() {
            self.pages.edit.source = !single;
            ui.close();
        }
        ui.add_enabled_ui(edit, |ui| {
            ui.menu_button("Dual Screen", |ui| {
                let choices = [
                    ("On", page.dual, !page.full_timeline, Some(!page.dual), None),
                    (
                        "Full Screen Timeline",
                        page.full_timeline,
                        page.dual,
                        None,
                        Some(!page.full_timeline),
                    ),
                ];
                for (label, mut on, enabled, dual, timeline) in choices {
                    let item = egui::Checkbox::new(&mut on, label);
                    if ui.add_enabled(enabled, item).clicked() {
                        let s = Screens {
                            dual,
                            timeline,
                            display: None,
                        };
                        let ctx = ui.ctx().clone();
                        if let Err(e) = self.set_screens(s, &ctx) {
                            self.desk.flash = Some((e, std::time::Instant::now()));
                        }
                        ui.close();
                    }
                }
            });
            ui.add_enabled_ui(!page.full_timeline, |ui| self.display_menu(ui));
        });
        ui.separator();
        let mut locked = self.pages.layout_locked;
        if ui.checkbox(&mut locked, "Lock Layout").changed() {
            self.send_request(Request::Window(WindowCommand::GuiLayoutLock {
                locked: Some(locked),
            }));
            ui.close();
        }
        let menu_id = ui.make_persistent_id("layout-presets-open");
        let was_open = ui.data(|d| d.get_temp::<bool>(menu_id)).unwrap_or(false);
        let r = ui.menu_button("Layout Presets", |ui| {
            if !was_open {
                self.pages.saved_layouts = bridge::ask().saved_layouts();
            }
            self.layout_menu_contents(ui);
        });
        ui.data_mut(|d| d.insert_temp(menu_id, r.inner.is_some()));
        if ui.button("Reset Layout").clicked() {
            self.send_request(Request::Window(WindowCommand::GuiLayoutReset {}));
            ui.close();
        }
    }

    fn display_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Primary Display", |ui| {
            let all = displays();
            if all.is_empty() {
                crate::controls::dialog::why(ui, "this system lists no displays");
            }
            for d in all {
                let now = self.pages.primary_display.as_deref() == Some(d.name.as_str());
                if ui.selectable_label(now, &d.name).clicked() {
                    let s = Screens {
                        dual: None,
                        timeline: None,
                        display: Some(d.name),
                    };
                    let ctx = ui.ctx().clone();
                    if let Err(e) = self.set_screens(s, &ctx) {
                        self.desk.flash = Some((e, std::time::Instant::now()));
                    }
                    ui.close();
                }
            }
        });
    }

    pub(crate) fn second_screen(
        &mut self,
        sheet_id: &SheetId,
        ctx: &egui::Context,
        screen: Screen,
    ) {
        let owner = self.desk.main_window;
        let mut window = std::mem::take(&mut self.pages.second_window);
        let mut open = true;
        self.pages.second_drawn = true;
        crate::controls::dialog::separate_window(
            ctx,
            &mut window,
            owner,
            &SECOND,
            &mut open,
            |ui| {
                let idle = self.timeline.drag().is_none();
                let mut hint = None;
                self.edit_screen(sheet_id, ui, screen, &mut hint);
                self.media_drag_overlay(ui.ctx());
                self.take_dropped(ui.ctx());
                if let Some(hint) = hint {
                    self.drop_hint(ui.ctx(), hint);
                }
                if let Some(map) = Map::to_root(ui.ctx()) {
                    self.hand_to_root(ui.ctx(), map, (idle, screen.has_viewers()));
                }
            },
        );
        self.pages.second_window = window;
        if !open {
            self.pages.edit.dual = false;
            self.pages.edit.full_timeline = false;
        }
    }

    fn hand_to_root(&mut self, ctx: &egui::Context, map: Map, (idle, viewers): (bool, bool)) {
        self.pool.map_bins(|r| map.rect(r));
        if viewers {
            self.viewer.map_areas(|r| map.rect(r));
        }
        if self.timeline.drag().is_none() {
            return;
        }
        if idle {
            self.timeline.move_press(|p| map.pos(p));
        }
        let events: Vec<egui::Event> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::PointerMoved(p) => Some(egui::Event::PointerMoved(map.pos(*p))),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed: false,
                        modifiers,
                    } => Some(egui::Event::PointerButton {
                        pos: map.pos(*pos),
                        button: *button,
                        pressed: false,
                        modifiers: *modifiers,
                    }),
                    _ => None,
                })
                .collect()
        });
        if events.is_empty() {
            return;
        }
        ctx.data_mut(|d| {
            d.get_temp_mut_or_default::<Pointer>(pointer_id())
                .0
                .extend(events);
        });
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

#[cfg(windows)]
mod native {
    use eframe::egui::{Rect, pos2};
    use windows_sys::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
        QueryDisplayConfig,
    };
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
    };
    use windows_sys::core::BOOL;

    pub(crate) const PHYSICAL: bool = true;

    fn text(wide: &[u16]) -> String {
        let n = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..n])
    }

    fn header(
        kind: i32,
        size: usize,
        adapter: windows_sys::Win32::Foundation::LUID,
        id: u32,
    ) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
        DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: kind,
            size: size as u32,
            adapterId: adapter,
            id,
        }
    }

    fn friendly(path: &DISPLAYCONFIG_PATH_INFO) -> Option<(String, String)> {
        let source = path.sourceInfo;
        let target = path.targetInfo;
        let mut from = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(),
                source.adapterId,
                source.id,
            ),
            ..Default::default()
        };
        let mut to = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: header(
                DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(),
                target.adapterId,
                target.id,
            ),
            ..Default::default()
        };
        // SAFETY: each header starts a whole packet of the size that it gives.
        let read = unsafe {
            DisplayConfigGetDeviceInfo(&raw mut from.header) == 0
                && DisplayConfigGetDeviceInfo(&raw mut to.header) == 0
        };
        let name = text(&to.monitorFriendlyDeviceName);
        (read && !name.is_empty()).then(|| (text(&from.viewGdiDeviceName), name))
    }

    fn friendly_names() -> Vec<(String, String)> {
        let (mut paths, mut modes) = (0u32, 0u32);
        // SAFETY: both counts are plain out-parameters.
        let sized =
            unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) };
        if sized != ERROR_SUCCESS {
            return Vec::new();
        }
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        // SAFETY: the arrays have the lengths of the counts, and QDC_ONLY_ACTIVE_PATHS takes a null topology.
        let read = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut paths,
                path.as_mut_ptr(),
                &mut modes,
                mode.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        if read != ERROR_SUCCESS {
            return Vec::new();
        }
        path.truncate(paths as usize);
        path.iter().filter_map(friendly).collect()
    }

    extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> BOOL {
        // SAFETY: found is the Vec of displays, alive and borrowed by nothing else during the enumeration.
        let found = unsafe { &mut *(found as *mut Vec<(String, RECT)>) };
        let mut info = MONITORINFOEXW {
            monitorInfo: MONITORINFO {
                cbSize: size_of::<MONITORINFOEXW>() as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: info is a whole MONITORINFOEXW with its size set, which GetMonitorInfoW takes.
        if unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) } != 0 {
            found.push((text(&info.szDevice), info.monitorInfo.rcMonitor));
        }
        1
    }

    pub(crate) fn displays() -> Vec<(String, Rect)> {
        let mut found: Vec<(String, RECT)> = Vec::new();
        // SAFETY: each runs only during this call, and found outlives it.
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(each),
                (&raw mut found) as LPARAM,
            )
        };
        let names = friendly_names();
        found
            .into_iter()
            .enumerate()
            .map(|(i, (device, r))| {
                let name = names
                    .iter()
                    .find(|(d, _)| *d == device)
                    .map_or_else(|| format!("Display {}", i + 1), |(_, n)| n.clone());
                let rect = Rect::from_min_max(
                    pos2(r.left as f32, r.top as f32),
                    pos2(r.right as f32, r.bottom as f32),
                );
                (name, rect)
            })
            .collect()
    }
}

#[cfg(target_os = "macos")]
mod native {
    use eframe::egui::{Rect, pos2, vec2};
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    pub(crate) const PHYSICAL: bool = false;

    pub(crate) fn displays() -> Vec<(String, Rect)> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Vec::new();
        };
        let screens = NSScreen::screens(mtm);
        let Some(first) = screens.firstObject() else {
            return Vec::new();
        };
        let top = first.frame().size.height;
        (0..screens.count())
            .map(|i| {
                let screen = screens.objectAtIndex(i);
                let f = screen.frame();
                let y = top - (f.origin.y + f.size.height);
                let rect = Rect::from_min_size(
                    pos2(f.origin.x as f32, y as f32),
                    vec2(f.size.width as f32, f.size.height as f32),
                );
                (screen.localizedName().to_string(), rect)
            })
            .collect()
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod native {
    use eframe::egui::Rect;

    pub(crate) const PHYSICAL: bool = false;

    pub(crate) fn displays() -> Vec<(String, Rect)> {
        Vec::new()
    }
}
