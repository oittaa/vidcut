use vidcut_project::model::SheetId;
use vidcut_project::model::{MarkerId, Project, TrackId, TrackKind, TrackView};

use super::MarkerDialog;
use super::edit_points::EditSel;

pub(crate) fn track_toggle_plan(
    p: &Project,
    sheet_id: &SheetId,
    kind: TrackKind,
    track: Option<usize>,
    auto_select: bool,
) -> (Vec<(TrackId, bool)>, String) {
    let kind_name = match kind {
        TrackKind::Video => "Video",
        _ => "Audio",
    };
    let current = |t: TrackView<'_>| if auto_select { t.auto_select } else { t.locked };
    if let Some(n) = track {
        let Some(t) = p
            .tracks(sheet_id)
            .iter()
            .find(|t| t.kind == kind && t.number() == n)
        else {
            return (Vec::new(), String::new());
        };
        let on = !current(t);
        let label = if auto_select {
            format!("Auto Select {}", t.place())
        } else if on {
            format!("Lock {}", t.place())
        } else {
            format!("Unlock {}", t.place())
        };
        return (vec![(t.id, on)], label);
    }
    let matching: Vec<TrackView<'_>> = p
        .tracks(sheet_id)
        .iter()
        .filter(|t| t.kind == kind)
        .collect();
    if matching.is_empty() {
        return (Vec::new(), String::new());
    }
    let on = !matching.iter().all(|t| current(*t));
    let change: Vec<(TrackId, bool)> = matching
        .into_iter()
        .filter(|t| current(*t) != on)
        .map(|t| (t.id, on))
        .collect();
    let label = if auto_select {
        let what = if on { "On" } else { "Off" };
        format!("Auto Select {what} for {kind_name}")
    } else if on {
        format!("Lock All {kind_name} Tracks")
    } else {
        format!("Unlock All {kind_name} Tracks")
    };
    (change, label)
}

impl crate::panels::timeline::TimelineView {
    pub(crate) fn open_marker(&mut self, id: MarkerId, p: &Project, sheet_id: &SheetId) {
        if let Some(k) = p.marker(sheet_id, id) {
            self.marker_dialog = Some(MarkerDialog {
                id,
                name: k.name.clone(),
                note: k.note.clone(),
                keywords: k.keywords.join(", "),
                color: k.color.clone(),
            });
        }
    }

    pub(crate) fn selected_edit_points(
        &self,
        p: Option<&Project>,
        sheet_id: &SheetId,
    ) -> (
        Option<crate::bridge::EditPoint>,
        Vec<crate::bridge::EditPoint>,
    ) {
        let point = |e: EditSel| {
            let track = p.and_then(|p| p.tracks(sheet_id).place_of(e.track))?;
            Some(crate::bridge::EditPoint {
                at: e.at,
                track,
                side: e.side.into(),
            })
        };
        let mut all = self.selected_edits();
        all.sort_by_key(|e| {
            let t = p.and_then(|p| p.tracks(sheet_id).by_id(e.track));
            (
                e.at,
                t.is_some_and(|t| t.kind == TrackKind::Audio),
                t.map_or(usize::MAX, |t| t.number()),
            )
        });
        (
            self.edit.and_then(point),
            all.into_iter().filter_map(point).collect(),
        )
    }
}
