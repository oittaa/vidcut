#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Jkl {
    Play(f64),
    Ramp(f64),
    Step(f64),
    Slow(f64),
    Stop,
}
