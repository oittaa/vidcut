#[cfg(test)]
use eframe::egui;
use vidcut_commands::{Request, WindowCommand};
#[cfg(test)]
use vidcut_settings::shortcuts::{Action, Bindings};

#[cfg(test)]
use crate::frame::shortcuts::{Fired, held};

pub(crate) struct ShuttleKeys {
    pub(crate) pressed: Vec<f64>,
    pub(crate) stop: bool,
    pub(crate) backward: bool,
    pub(crate) forward: bool,
    pub(crate) now: f64,
}

pub(super) const HOLD: f64 = 0.25;
pub(super) const SLOW: f64 = 0.5;
pub(super) const RAMP_DELAY: f64 = 0.5;
pub(super) const RAMP_TICK: f64 = 0.05;
pub(super) const RAMP_RATE: f64 = 1.4;
pub(super) const RAMP_MIN: f64 = 0.5;
pub(super) const RAMP_MAX: f64 = 64.0;

pub(crate) use crate::controls::jkl::Jkl;

#[derive(Debug, Default)]
pub(crate) struct Shuttle {
    held: Option<Held>,
    ramp: Option<RampHold>,
}

#[derive(Debug, Clone, Copy)]
struct Held {
    dir: f64,
    since: f64,
    slow: bool,
}

#[derive(Debug, Clone, Copy)]
struct RampHold {
    dir: f64,
    since: f64,
    last_tick: f64,
    prior: f64,
    ramping: bool,
}

impl Shuttle {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn keys_with(
        &mut self,
        pressed: &[f64],
        k: bool,
        j: bool,
        l: bool,
        now: f64,
        ramp_enabled: bool,
        current_speed: f64,
        step: f64,
    ) -> Vec<Jkl> {
        let mut out = Vec::new();
        for &dir in pressed {
            out.extend(self.let_go());
            self.ramp = None;
            match k {
                true => {
                    self.held = Some(Held {
                        dir,
                        since: now,
                        slow: false,
                    })
                }
                false => {
                    out.push(Jkl::Play(dir));
                    if ramp_enabled {
                        self.ramp = Some(RampHold {
                            dir,
                            since: now,
                            last_tick: now,
                            prior: current_speed,
                            ramping: false,
                        });
                    }
                }
            }
        }
        if k {
            self.ramp = None;
        }
        if let Some(h) = &mut self.held {
            let down = if h.dir > 0.0 { l } else { j };
            if !(k && down) {
                out.extend(self.let_go());
            } else if !h.slow && now - h.since >= HOLD {
                h.slow = true;
                out.push(Jkl::Slow(h.dir * SLOW));
            }
        }
        if !ramp_enabled {
            self.ramp = None;
        } else if let Some(r) = &mut self.ramp {
            let down = if r.dir > 0.0 { l } else { j };
            if !down {
                if r.ramping {
                    out.push(match r.prior == 0.0 {
                        true => Jkl::Stop,
                        false => Jkl::Ramp(r.prior),
                    });
                }
                self.ramp = None;
            } else if now - r.since >= RAMP_DELAY && (!r.ramping || now - r.last_tick >= RAMP_TICK)
            {
                r.ramping = true;
                r.last_tick = now;
                let elapsed = now - r.since - RAMP_DELAY;
                let base = if r.prior * r.dir > 0.0 {
                    (r.prior.abs() * step).clamp(RAMP_MIN, RAMP_MAX)
                } else {
                    1.0
                };
                let speed =
                    r.dir * (base * 2.0_f64.powf(elapsed * RAMP_RATE)).clamp(RAMP_MIN, RAMP_MAX);
                out.push(Jkl::Ramp(speed));
            }
        }
        out
    }

    pub(super) fn input_with(
        &mut self,
        keys: ShuttleKeys,
        ramp_enabled: bool,
        current_speed: f64,
        step: f64,
    ) -> Vec<Jkl> {
        self.keys_with(
            &keys.pressed,
            keys.stop,
            keys.backward,
            keys.forward,
            keys.now,
            ramp_enabled,
            current_speed,
            step,
        )
    }

    pub(super) fn cancel_ramp(&mut self) -> Option<f64> {
        self.ramp.take().filter(|r| r.ramping).map(|r| r.prior)
    }

    pub(super) fn due(&self, now: f64) -> Option<f64> {
        let slow_due = self
            .held
            .filter(|h| !h.slow)
            .map(|h| (h.since + HOLD - now).max(0.0));
        let ramp_due = self.ramp.map(|r| match r.ramping {
            false => (r.since + RAMP_DELAY - now).max(0.0),
            true => (r.last_tick + RAMP_TICK - now).max(0.0),
        });
        match (slow_due, ramp_due) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn let_go(&mut self) -> Option<Jkl> {
        self.held.take().map(|h| match h.slow {
            true => Jkl::Stop,
            false => Jkl::Step(h.dir),
        })
    }
}

#[cfg(test)]
impl Shuttle {
    fn keys(&mut self, pressed: &[f64], k: bool, j: bool, l: bool, now: f64) -> Vec<Jkl> {
        self.keys_with(pressed, k, j, l, now, false, 0.0, 2.0)
    }

    fn input(&mut self, b: &Bindings, input: &egui::InputState) -> Vec<Jkl> {
        let fired = Fired::of(b, input);
        let pressed: Vec<f64> = fired
            .iter()
            .filter_map(|(action, repeat)| match (action, repeat) {
                (Action::PlayForward, false) => Some(1.0),
                (Action::PlayBackward, false) => Some(-1.0),
                _ => None,
            })
            .collect();
        self.input_with(
            ShuttleKeys {
                pressed,
                stop: held(b, input, Action::Stop),
                backward: held(b, input, Action::PlayBackward),
                forward: held(b, input, Action::PlayForward),
                now: input.time,
            },
            false,
            0.0,
            2.0,
        )
    }
}

fn cancel_ramp_request(prior: f64) -> Request {
    let cmd = match prior == 0.0 {
        true => WindowCommand::PlayerPause { viewer: None },
        false => WindowCommand::PlayerPlay {
            speed: Some(prior),
            viewer: None,
            smooth: true,
        },
    };
    Request::Window(cmd)
}

impl crate::panels::viewer::ViewerUi {
    pub(crate) fn cancel_shuttle_ramp(&mut self) -> Option<Request> {
        self.shuttle.cancel_ramp().map(cancel_ramp_request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Key;

    fn input(events: Vec<egui::Event>, down: &[Key]) -> egui::InputState {
        let mut input = egui::InputState::default();
        input.events = events;
        input.keys_down = down.iter().copied().collect();
        input
    }

    fn key(key: Key, pressed: bool, repeat: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_repeat_of_l_held_alone_is_not_a_press() {
        let input = input(vec![key(Key::L, true, true)], &[Key::L]);
        assert_eq!(Shuttle::default().input(&Bindings::default(), &input), []);
    }

    #[test]
    fn a_tap_of_j_while_k_is_down_steps_a_frame_backward() {
        let input = input(
            vec![key(Key::J, true, false), key(Key::J, false, false)],
            &[Key::K],
        );
        assert_eq!(
            Shuttle::default().input(&Bindings::default(), &input),
            [Jkl::Step(-1.0)]
        );
    }

    #[test]
    fn a_hold_that_could_still_be_a_tap_wants_a_frame_when_it_turns_slow() {
        let mut s = Shuttle::default();
        s.keys(&[1.0], true, false, true, 0.0);
        assert_eq!(s.due(0.125), Some(0.125));
    }

    #[test]
    fn slow_play_wants_no_frame_for_the_hold() {
        let mut s = Shuttle::default();
        s.keys(&[1.0], true, false, true, 0.0);
        s.keys(&[], true, false, true, 0.3);
        assert_eq!(s.due(0.4), None);
    }

    #[test]
    fn no_key_held_wants_no_frame() {
        assert_eq!(Shuttle::default().due(1.0), None);
    }

    #[test]
    fn l_alone_plays_forward() {
        assert_eq!(
            Shuttle::default().keys(&[1.0], false, false, true, 0.0),
            [Jkl::Play(1.0)]
        );
    }

    #[test]
    fn a_tap_of_l_with_k_held_steps_a_frame_forward() {
        assert_eq!(
            Shuttle::default().keys(&[1.0], true, false, false, 0.0),
            [Jkl::Step(1.0)]
        );
    }

    #[test]
    fn l_held_with_k_does_nothing_while_it_could_still_be_a_tap() {
        let mut s = Shuttle::default();
        s.keys(&[1.0], true, false, true, 0.0);
        assert_eq!(s.keys(&[], true, false, true, 0.2), []);
    }

    #[test]
    fn l_let_go_within_a_quarter_second_steps_a_frame_forward() {
        let mut s = Shuttle::default();
        s.keys(&[1.0], true, false, true, 0.0);
        assert_eq!(s.keys(&[], true, false, false, 0.2), [Jkl::Step(1.0)]);
    }

    #[test]
    fn j_held_with_k_for_a_quarter_second_plays_backward_at_half_speed() {
        let mut s = Shuttle::default();
        s.keys(&[-1.0], true, true, false, 0.0);
        assert_eq!(s.keys(&[], true, true, false, 0.25), [Jkl::Slow(-0.5)]);
    }

    #[test]
    fn slow_play_starts_once() {
        let mut s = Shuttle::default();
        s.keys(&[1.0], true, false, true, 0.0);
        s.keys(&[], true, false, true, 0.3);
        assert_eq!(s.keys(&[], true, false, true, 0.6), []);
    }

    #[test]
    fn letting_l_go_stops_slow_play() {
        let mut s = Shuttle::default();
        s.keys(&[1.0], true, false, true, 0.0);
        s.keys(&[], true, false, true, 0.3);
        assert_eq!(s.keys(&[], true, false, false, 0.9), [Jkl::Stop]);
    }

    #[test]
    fn letting_k_go_stops_slow_play() {
        let mut s = Shuttle::default();
        s.keys(&[-1.0], true, true, false, 0.0);
        s.keys(&[], true, true, false, 0.3);
        assert_eq!(s.keys(&[], false, true, false, 0.9), [Jkl::Stop]);
    }

    #[test]
    fn letting_k_go_and_pressing_l_again_stops_slow_play_then_plays() {
        let mut s = Shuttle::default();
        s.keys(&[1.0], true, false, true, 0.0);
        s.keys(&[], true, false, true, 0.3);
        assert_eq!(
            s.keys(&[1.0], false, false, true, 0.9),
            [Jkl::Stop, Jkl::Play(1.0)]
        );
    }

    #[test]
    fn j_pressed_during_slow_play_forward_stops_it_and_waits_to_tell_a_tap() {
        let mut s = Shuttle::default();
        s.keys(&[1.0], true, false, true, 0.0);
        s.keys(&[], true, false, true, 0.3);
        assert_eq!(s.keys(&[-1.0], true, true, true, 0.9), [Jkl::Stop]);
    }

    #[test]
    fn holding_l_alone_ramps_after_half_second_and_stops_on_release() {
        let mut s = Shuttle::default();
        assert_eq!(
            s.keys_with(&[1.0], false, false, true, 0.0, true, 0.0, 2.0),
            [Jkl::Play(1.0)]
        );
        assert_eq!(s.due(0.2), Some(0.3));
        let ramped = s.keys_with(&[], false, false, true, 1.0, true, 1.0, 2.0);
        assert!(matches!(ramped.as_slice(), [Jkl::Ramp(v)] if *v > 1.5));
        assert_eq!(
            s.keys_with(&[], false, false, false, 1.1, true, 2.0, 2.0),
            [Jkl::Stop]
        );
    }

    #[test]
    fn releasing_ramped_l_restores_prior_speed() {
        let mut s = Shuttle::default();
        s.keys_with(&[1.0], false, false, true, 0.0, true, 2.0, 2.0);
        let ramped = s.keys_with(&[], false, false, true, 0.6, true, 4.0, 2.0);
        assert!(matches!(ramped.as_slice(), [Jkl::Ramp(v)] if *v > 4.0));
        assert_eq!(
            s.keys_with(&[], false, false, false, 0.7, true, 4.5, 2.0),
            [Jkl::Ramp(2.0)]
        );
    }

    #[test]
    fn ramping_keeps_prior_up_to_max_and_cancel_ramp_clears_hold() {
        let mut s = Shuttle::default();
        s.keys_with(&[1.0], false, false, true, 0.0, true, 32.0, 2.0);
        let ramped = s.keys_with(&[], false, false, true, 0.6, true, 64.0, 2.0);
        assert_eq!(ramped, [Jkl::Ramp(64.0)]);
        assert_eq!(s.cancel_ramp(), Some(32.0));
        assert_eq!(
            s.keys_with(&[], false, false, false, 0.7, true, 64.0, 2.0),
            Vec::new()
        );
    }
}
