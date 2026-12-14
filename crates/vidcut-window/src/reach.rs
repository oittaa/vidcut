#[derive(Debug)]
pub(crate) struct Reach(Vec<i64>);

impl Reach {
    pub(crate) fn of(ends: impl Iterator<Item = Option<i64>>) -> Self {
        let mut far = i64::MIN;
        let reach = ends.map(|end| {
            far = far.max(end.unwrap_or(far));
            far
        });
        Self(reach.collect())
    }

    pub(crate) fn first_past(&self, at: i64) -> usize {
        self.0.partition_point(|&end| end <= at)
    }
}
