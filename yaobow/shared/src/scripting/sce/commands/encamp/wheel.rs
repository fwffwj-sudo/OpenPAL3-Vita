//! PAL3 1.04, SetUI(10) and the Encampment component. See evidence
//! in docs/reverse/ENCAMP.md, including the reset dispatched on entry.
use crate::openpal3::{
    combat::CombatRng,
    loaders::stats::StatsData,
    states::{persistent_state::PersistentState, stats::Resource},
};

#[derive(Clone, Debug, Default)]
pub(super) struct Wheel {
    pub angle: f32,
    speed: f32,
    pub braking: bool,
    pub heads: Option<[i32; 4]>,
    paid: bool,
}

impl Wheel {
    // The PC advances the child once per update, using the new speed, not
    // speed * dt. 0x44fe9e -> 0x52ca10 -> 0x52c8a0 resets the cap to five.
    pub fn advance(&mut self, dt: f32) -> bool {
        if self.paid || !dt.is_finite() || dt <= 0. {
            return false;
        }
        let delta = f64::from(dt.min(0.1) * 36.6) * f64::from(0.08f32);
        let speed = f64::from(self.speed);
        self.speed = if self.braking {
            (speed - delta).max(0.) as f32
        } else {
            (speed + delta).min(5.) as f32
        };
        // 0x52c526 sets the direction to 1. 0x44301f discards overshoot.
        let next = self.angle - self.speed;
        self.angle = if next < 0. { 359. } else { next };
        self.braking && self.speed == 0.
    }

    pub fn percent(&self) -> i32 {
        match 360. - self.angle {
            a if a <= 180. => 0,
            a if a <= 270. => 30,
            a if a <= 318.6 => 50,
            a if a <= 354.2 => 75,
            a if a <= 359. => 100,
            _ => 0,
        }
    }

    // 0x52d5b0 chooses with replacement. Reject absent members. Never
    // sample an empty party, even if the script runs in a damaged slot.
    pub fn shuffle(&mut self, mask: u8, rng: &mut CombatRng) {
        if mask & 31 == 0 || self.paid {
            return;
        }
        self.heads = Some(std::array::from_fn(|_| loop {
            let id = (rng.next_u15() % 5) as i32;
            if mask & (1 << id) != 0 {
                return id;
            }
        }));
    }

    pub fn matched(&self) -> Option<i32> {
        let heads = self.heads?;
        heads.iter().all(|&role| role == heads[0]).then_some(heads[0])
    }

    pub fn settle(&mut self, state: &mut PersistentState, data: &StatsData) {
        if self.paid || !self.braking || self.speed != 0. || self.heads.is_none() {
            return;
        }
        self.paid = true;
        let special = self.matched().filter(|&role| state.party().contains(role));
        match special {
            Some(role @ (0 | 4)) => {
                for resource in [Resource::Hp, Resource::Qi, Resource::Mp] {
                    state.stats_mut().restore_resource(role, resource, data);
                }
            }
            Some(role @ 1..=3) => {
                state.add_favor(role, 10);
                heal(state, data, role, self.percent());
            }
            _ => {}
        }
        // 0x52d43a is unconditional, including a second HP grant for a
        // matching heroine. Round the two calls independently.
        for role in 0..5 {
            if state.party().contains(role) {
                heal(state, data, role, self.percent());
            }
        }
    }
}

fn heal(state: &mut PersistentState, data: &StatsData, role: i32, percent: i32) {
    if let Some(max) = state.stats().attributes(role, data)
        && let Some(member) = state.stats().character(role)
    {
        let hp = recovered(member.current().hp, max.hp, percent);
        state.stats_mut().set_resource(role, Resource::Hp, hp, data);
    }
}

fn recovered(current: i32, max: i32, percent: i32) -> i32 {
    // 0x52d456 loads 0.01f32 into x87. Truncation is after adding HP.
    let gain = f64::from(percent) * f64::from(0.01f32) * f64::from(max);
    ((f64::from(current) + gain) as i32).min(max).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encamp_pointer_replays_entry_stop_and_wrap() {
        for (hz, brake, end, angle, percent) in [
            (60., 1, 2, 359., 0),
            (60., 60, 121, 183.36882, 0),
            (60., 63, 127, 165.3616, 30),
            (60., 75, 151, 84.54881, 50),
            (60., 81, 163, 38.87201, 75),
            (60., 125, 228, 95.34631, 30),
            (60., 143, 246, 5.3463435, 100),
            (60., 250, 353, 191.07439, 0),
            (30., 60, 112, 59.09757, 50),
            (30., 71, 123, 4.0975723, 100),
            (30., 120, 172, 118.41757, 30),
        ] {
            let mut wheel = Wheel::default();
            for frame in 0..end {
                wheel.braking = frame >= brake;
                assert_eq!(wheel.advance(1. / hz), frame + 1 == end, "{hz} {frame}");
            }
            assert!((wheel.angle - angle).abs() < 0.001, "{:?}", wheel);
            assert_eq!(wheel.percent(), percent);
        }
        let sectors = [0., 1., 5.79, 5.8, 41.4, 90., 180., 359.];
        assert_eq!(
            sectors.map(|angle| Wheel { angle, ..Default::default() }.percent()),
            [0, 100, 100, 75, 50, 30, 0, 0]
        );
    }

    #[test]
    fn encamp_draws_match_pc_and_healing_truncates_each_time() {
        let mut wheel = Wheel::default();
        let mut rng = CombatRng::new(0);
        wheel.shuffle(0, &mut rng);
        assert_eq!(rng.draws(), 0);
        wheel.shuffle(11, &mut rng);
        assert_eq!(wheel.heads, Some([3, 3, 0, 0]));
        for mask in 1..32 {
            wheel.shuffle(mask, &mut rng);
            assert!(wheel.heads.unwrap().iter().all(|&id| mask & (1 << id) != 0));
        }
        assert_eq!([0, 30, 50, 75, 100].map(|r| recovered(0, 100, r)), [0, 29, 49, 74, 99]);
        assert_eq!(recovered(recovered(0, 100, 30), 100, 30), 58);
        assert_eq!(recovered(88, 100, 30), 100);
    }

    #[test]
    fn encamp_special_awards_apply_once_to_present_roles_only() {
        let data = crate::openpal3::loaders::stats::test_data();
        for matched in [Some(0), Some(1), Some(2), Some(3), Some(4), None] {
            let mut state = PersistentState::new("OpenPAL3".into());
            for id in 0..5 {
                state.party_mut().set_in_team(id, true);
                for stat in [Resource::Hp, Resource::Qi, Resource::Mp] {
                    state.stats_mut().set_resource(id, stat, 1, &data);
                }
            }
            let mut wheel = Wheel {
                angle: 120.,
                braking: true,
                heads: Some(matched.map_or([1, 3, 3, 1], |id| [id; 4])),
                ..Default::default()
            };
            wheel.settle(&mut state, &data);
            wheel.settle(&mut state, &data);
            let json = serde_json::to_string(&state).unwrap();
            let state: PersistentState = serde_json::from_str(&json).unwrap();
            for id in 0..5 {
                let current = state.stats().character(id).unwrap().current();
                let max = state.stats().attributes(id, &data).unwrap();
                let special = matched == Some(id);
                let full = special && matches!(id, 0 | 4);
                assert_eq!(state.favor(id), if special && !full { 30 } else { 20 });
                let normal = recovered(1, max.hp, 30);
                let hp = if full { max.hp } else if special { recovered(normal, max.hp, 30) } else { normal };
                assert_eq!(current.hp, hp);
                assert_eq!((current.qi, current.mp), if full { (max.qi, max.mp) } else { (1, 1) });
            }
        }
        let mut state = PersistentState::new("OpenPAL3".into());
        let mut wheel = Wheel {
            angle: 190.,
            heads: Some([1; 4]),
            braking: true,
            ..Default::default()
        };
        let before = state.stats().character(1).unwrap().current();
        wheel.settle(&mut state, &data);
        assert_eq!(state.favor(1), 20);
        assert_eq!(state.stats().character(1).unwrap().current(), before);
        state.party_mut().set_in_team(1, true);
        let mut zero = Wheel { paid: false, ..wheel };
        zero.settle(&mut state, &data);
        assert_eq!(state.favor(1), 30);
        assert_eq!(state.stats().character(1).unwrap().current(), before);
    }
}
