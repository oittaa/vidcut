pub(crate) struct Desk {
    pub(crate) display: Option<String>,
    pub(crate) main_window: Option<eframe::wgpu::rwh::RawWindowHandle>,
    pub(crate) left: crate::controls::labels::LeftTab,
    pub(crate) flash: Option<(String, std::time::Instant)>,
    pub(crate) notice_shown: Option<(u64, f64)>,
    pub(crate) notices_done: u64,
    pub(crate) title: String,
    pub(crate) theme: Option<std::sync::Arc<vidcut_settings::themes::Theme>>,
    pub(crate) kept: crate::controls::kept::Kept,
    pub(crate) cells: Option<crate::controls::video::Cells>,
    pub(crate) drawer: Option<crate::controls::video::Drawer>,
    pub(crate) pickers: std::sync::Arc<dyn crate::panels::export::Dialogs>,
    pub(crate) folders: crate::controls::folders::Folders,
    pub(crate) tiles: Option<Box<dyn crate::bridge::Strips>>,
    pub(crate) page: vidcut_commands::Page,
    pub(crate) asked: bool,
    pub(crate) jobs_window: crate::frame::window::Tool,
    pub(crate) key_window: crate::frame::window::Tool,
    pub(crate) sync_clips_window: crate::frame::window::Tool,
    pub(crate) transcription_window: crate::frame::window::Tool,
}

impl Desk {
    pub(crate) fn new(tiles: Box<dyn crate::bridge::Strips>) -> Self {
        Self {
            asked: false,
            display: Default::default(),
            main_window: Default::default(),
            left: Default::default(),
            flash: Default::default(),
            notice_shown: Default::default(),
            notices_done: Default::default(),
            title: Default::default(),
            theme: Default::default(),
            kept: Default::default(),
            cells: Default::default(),
            drawer: Default::default(),
            pickers: std::sync::Arc::new(crate::panels::export::RfdDialogs),
            folders: crate::controls::folders::Folders::load(),
            tiles: Some(tiles),
            page: Default::default(),
            jobs_window: Default::default(),
            key_window: Default::default(),
            sync_clips_window: Default::default(),
            transcription_window: Default::default(),
        }
    }

    pub(crate) fn flush_windows(&mut self) {
        self.jobs_window.flush();
        self.transcription_window.flush();
    }
}
