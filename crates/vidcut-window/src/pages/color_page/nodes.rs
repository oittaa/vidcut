use vidcut_project::model::Grade;

impl crate::pages::effects_page::EffectsPage {
    pub(crate) fn current_grade_node(&self, g: &Grade) -> Option<u32> {
        let n = *self.grade_nodes().last()?;
        g.node(n).map(|_| n)
    }
}
