pub(crate) fn timecode_input(
    text: &str,
    shown: &str,
    dropped: i64,
    digits: usize,
) -> Option<String> {
    let text = text.trim();
    let relative = text.starts_with(['+', '-']);
    let t = text.trim_start_matches(['+', '-', '=']);
    if t.is_empty() {
        return None;
    }
    if t.chars().all(|c| c.is_ascii_digit()) {
        let width = 6 + digits;
        let padded = format!("{t:0>width$}");
        let d = &padded[padded.len() - width..];
        let kept = shown_places(shown, digits)
            .filter(|_| !relative)
            .unwrap_or_else(|| "0".repeat(width));
        let cut = width.saturating_sub(t.len());
        let place = |a: usize, b: usize| if b <= cut { &kept[a..b] } else { &d[a..b] };
        let field = |a: usize, b: usize| place(a, b).parse::<i64>().unwrap_or(0);
        let (m, s, mut f) = (field(2, 4), field(4, 6), field(6, width));
        if s == 0 && f < dropped && m % 10 != 0 {
            f = dropped;
        }
        return Some(format!("{}:{m:02}:{s:02}:{f:0digits$}", place(0, 2)));
    }
    Some(t.to_string())
}

fn shown_places(shown: &str, digits: usize) -> Option<String> {
    let parts: Vec<&str> = shown.trim().split([':', ';']).collect();
    let fits = parts.len() == 4
        && parts
            .iter()
            .zip([2, 2, 2, digits])
            .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_digit()));
    fits.then(|| parts.concat())
}
