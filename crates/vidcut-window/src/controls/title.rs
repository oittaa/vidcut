use vidcut_project::model::{Title, TitleKind, TitleStyle};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Template {
    pub(crate) label: String,
    pub(crate) title: Title,
    pub(crate) look: Option<String>,
    pub(crate) tip: String,
}

impl Template {
    pub(crate) fn titles_add(&self) -> vidcut_commands::TitlesAdd {
        let mut add = vidcut_commands::TitlesAdd::new(self.title.text.clone());
        match &self.look {
            Some(l) => add.look = Some(l.clone()),
            None => {
                if self.title.kind != TitleKind::Text {
                    add.kind = Some(self.title.kind);
                }
                add.align = self.title.align;
                if self.title.style != TitleStyle::default() {
                    add.style = Some(self.title.style.clone());
                }
            }
        }
        add
    }
}
