use anyhow::{Context, Result, bail};
use crosscom::ComRc;
use radiance::comdef::IEntity;

use crate::openpal3::{comdef::IRoleController, scene::RoleController};

use super::{blink_travel::BlinkAlpha, ending_group::EndingGroup};

#[derive(Clone)]
pub(super) struct OpacityRestore {
    start: f32,
    hidden: bool,
    captured: Option<f32>,
    finished: bool,
}

impl OpacityRestore {
    pub(super) fn new(start: f32, hidden: bool) -> Self {
        Self {
            start,
            hidden,
            captured: None,
            finished: false,
        }
    }
    pub(super) fn finished(&self) -> bool {
        self.finished
    }
    pub(super) fn advance_to(&mut self, now: f32, current: f32) -> Vec<(bool, f32)> {
        if self.finished {
            return Vec::new();
        }
        let captured = *self.captured.get_or_insert(current);
        // 0x501330 refuses to brighten an already dimmer model. Both
        // directions sample the current alpha once and run for one second.
        const HIDDEN: f32 = 0.44;
        if (self.hidden && captured < HIDDEN) || (!self.hidden && captured >= 0.99) {
            self.finished = true;
            return Vec::new();
        }
        let elapsed = f64::from(now) - f64::from(self.start);
        let end = if self.hidden { HIDDEN } else { 1. };
        let alpha = (f64::from(captured)
            + (f64::from(end) - f64::from(captured)) * elapsed.min(1.)) as f32;
        let mut requests = vec![(true, alpha)];
        if elapsed > 1. {
            requests.push((self.hidden, end));
            self.finished = true;
        }
        requests
    }
}

/// Native group22 / 0x501410: unowned, one-second restore, even if cancelled.
/// Capture occurs on first dispatch, not at condition-clear admission.
pub(in crate::openpal3) struct ActorOpacityRestore {
    controller: ComRc<IRoleController>,
    task: OpacityRestore,
    group: EndingGroup,
}

impl ActorOpacityRestore {
    pub fn new(entity: ComRc<IEntity>, start: f32) -> Result<Self> {
        Self::transition(entity, start, false)
    }

    pub(super) fn transition(entity: ComRc<IEntity>, start: f32, hidden: bool) -> Result<Self> {
        let controller = RoleController::get_role_controller(entity)
            .context("Missing opacity restore controller")?;
        Ok(Self {
            controller,
            task: OpacityRestore::new(start, hidden),
            group: EndingGroup::new(start, &[0.])?,
        })
    }

    pub fn active(&self) -> bool {
        self.group.active()
    }

    pub(super) fn hidden(&self) -> bool {
        self.task.hidden
    }

    pub fn advance_to(&mut self, now: f32, cancelled: bool) -> Result<()> {
        let role = self.controller.inner::<RoleController>();
        self.group.advance_to(now, cancelled, true, |_, _, _| {
            let previous = role.model_alpha();
            let mut next = self.task.clone();
            // Only the last alpha write of the frame reaches the model.
            if let Some(&(enabled, value)) = next.advance_to(now, previous.unwrap_or(1.)).last() {
                let alpha = match BlinkAlpha::from_native_request(enabled, value) {
                    BlinkAlpha::Opaque => None,
                    BlinkAlpha::Translucent(value) => Some(value),
                };
                if !role.set_model_alpha(alpha) {
                    bail!("Cannot apply opacity restore");
                }
            }
            self.task = next;
            Ok(self.task.finished)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fire_hide_captures_once_and_does_not_brighten_a_dimmer_model() {
        let mut fade = OpacityRestore { start: 2., hidden: true, captured: None, finished: false };
        let mut dimmer = fade.clone();
        assert!(dimmer.advance_to(2., 0.3).is_empty() && dimmer.finished);
        assert_eq!(fade.advance_to(2., 1.), [(true, 1.)]);
        assert_eq!(fade.advance_to(2.5, 0.8), [(true, 0.72)]);
        assert_eq!(fade.advance_to(3., 0.72), [(true, 0.44)]);
        assert!(!fade.finished);
        assert_eq!(fade.advance_to(3.1, 0.44).last(), Some(&(true, 0.44)));
        assert!(fade.finished);
    }

    #[test]
    #[ignore = "requires PAL3_VICTORY_OPACITY_ORACLE; original condition setter and central scheduler"]
    fn restore_matches_native_victory_clear_and_cancelled_group_scheduler() {
        let native: serde_json::Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_VICTORY_OPACITY_ORACLE").unwrap()).unwrap(),
        )
        .unwrap();
        for case in native["cases"].as_array().unwrap() {
            assert_eq!(case["after"]["condition23"], false);
            if !case["enabled"].as_bool().unwrap() {
                assert_eq!(case["after"]["groups"], 0);
                continue;
            }
            assert_eq!(case["after"]["owner"], -1);
            assert_eq!(case["after"]["cancelled"], false);
            let start = case["start"].as_f64().unwrap() as f32;
            let mut task = OpacityRestore {
                start,
                hidden: false,
                captured: None,
                finished: false,
            };
            let mut group = EndingGroup::new(start, &[0.]).unwrap();
            let initial = case["alpha"].as_f64().unwrap() as f32;
            let mut alpha = (initial != 1.).then_some(initial);
            for frame in case["frames"].as_array().unwrap() {
                let now = frame["now"].as_f64().unwrap() as f32;
                let mut writes = Vec::new();
                group
                    .advance_to(now, case["cancel"].as_bool().unwrap(), true, |_, _, _| {
                        for (enabled, value) in task.advance_to(now, alpha.unwrap_or(1.)) {
                            let enabled = enabled && value <= 0.98;
                            alpha = enabled.then_some(value);
                            writes.push((enabled, if enabled { value } else { 1. }));
                        }
                        Ok(task.finished)
                    })
                    .unwrap();
                let expected: Vec<_> = frame["writes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|write| {
                        (
                            write["enabled"].as_bool().unwrap(),
                            write["value"].as_f64().unwrap() as f32,
                        )
                    })
                    .collect();
                assert_eq!(writes, expected, "{case}");
                assert_eq!(group.active(), frame["active"].as_bool().unwrap(), "{case}");
                assert_eq!(alpha, frame["alpha"].as_f64().map(|value| value as f32));
            }
        }
    }
}
