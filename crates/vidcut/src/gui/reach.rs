#[derive(Debug)]
pub struct Reach(Vec<i64>);

impl Reach {
    pub fn of(ends: impl Iterator<Item = Option<i64>>) -> Self {
        let mut far = i64::MIN;
        let reach = ends.map(|end| {
            far = far.max(end.unwrap_or(far));
            far
        });
        Self(reach.collect())
    }

    pub fn first_past(&self, at: i64) -> usize {
        self.0.partition_point(|&end| end <= at)
    }
}
