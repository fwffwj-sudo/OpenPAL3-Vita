//! 0x4fdb10, 0x4fdd90 and 0x4fdfc0. Native numbers, misses and
//! consumable labels take a draw from the combat RNG on their first
//! group scan. Recording the hit is too early for that draw.
use super::*;
use crate::openpal3::combat::{arena::BattleArena, ending_group::GROUP_CAPACITY};
use crate::openpal3::{combat::status_opacity::OpacityRestore, scene::RoleController};
use radiance::{comdef::IEntityExt, math::Vec3};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::openpal3::combat) enum Value {
    Hp(i32, bool),
    Heal(i32),
    Barrier,
    Qi(i32),
    Mp(i32),
    Miss,
    Dodge,
    Condition,
    Opacity(bool),
    Money(i32),
    Gu,
}

impl Value {
    fn duration(self) -> f32 {
        match self {
            Self::Hp(..) => 2.,
            Self::Heal(_) | Self::Qi(_) | Self::Mp(_) => 2.5,
            Self::Barrier | Self::Miss | Self::Dodge => 1.,
            Self::Condition => 0.,
            Self::Opacity(_) => 1.,
            Self::Money(_) => 3.,
            Self::Gu => 3.5,
        }
    }
    fn text(self) -> bool {
        matches!(self, Self::Money(_) | Self::Gu)
    }
    fn label(self) -> String {
        match self {
            Self::Miss | Self::Dodge => "闪避".into(),
            Self::Condition | Self::Opacity(_) => unreachable!(),
            Self::Gu => "蛊-1".into(),
            Self::Money(n) => format!("{n}文"),
            Self::Barrier => "0".into(),
            Self::Hp(n, _) | Self::Heal(n) | Self::Qi(n) | Self::Mp(n) => n.to_string(),
        }
    }
    fn rgb(self) -> [u8; 3] {
        // PAL3 hands gbEngine a packed AABBGGRR color.
        match self {
            Self::Hp(..) | Self::Barrier => [255, 50, 50],
            Self::Heal(_) => [0, 255, 0],
            Self::Qi(_) => [162, 224, 251],
            Self::Mp(_) => [213, 168, 250],
            Self::Condition | Self::Opacity(_) => unreachable!(),
            Self::Miss | Self::Dodge | Self::Money(_) | Self::Gu => [255, 255, 50],
        }
    }
}

#[derive(Clone, Copy)]
struct Pending {
    index: usize,
    slot: usize,
    start: f32,
    value: Value,
}

struct Number {
    source: Pending,
    anchor: Vec3,
    row: i32,
    random: i32,
    fade: Option<OpacityRestore>,
    done: bool,
}

pub(in crate::openpal3::combat) struct Label {
    pub position: Vec3,
    pub text: String,
    pub offset: [i32; 2],
    pub color: [u8; 4],
}

impl Number {
    fn label(&self, now: f32) -> Label {
        let value = self.source.value;
        let elapsed = f64::from(now) - f64::from(self.source.start);
        let progress = (elapsed / f64::from(value.duration())).min(1.);
        // Only 0x4fdd90 spills the fraction before computing alpha.
        let p = if matches!(value, Value::Miss | Value::Dodge) {
            f64::from(progress as f32)
        } else {
            progress
        };
        let [r, g, b] = value.rgb();
        let x = self.random - if value.text() { 32 } else { 16 };
        let y = if matches!(value, Value::Miss | Value::Dodge) {
            16 - (p * 32.).round_ties_even() as i32
        } else {
            self.row - ((elapsed * 30.) as f32).round_ties_even() as i32
        };
        Label {
            position: self.anchor,
            text: value.label(),
            offset: [x, y],
            color: [r, g, b, (((1. - p) * 255.) as f32).round_ties_even() as u8],
        }
    }
}

#[derive(Default)]
pub(in crate::openpal3::combat) struct Feedback {
    // No group manager for pure effect calculations. On the desktop
    // +110 gates HP-only groups, independently of +241/+242 on the role.
    models: Option<[bool; ACTOR_SLOTS]>,
    now: f32,
    // Model orders and feedback share the ascending group table. A new
    // group allocated in a lower hole waits until the next 0x4fca80 pass.
    actors: [Option<usize>; ACTOR_SLOTS],
    pending: Vec<Pending>,
    live: Vec<Number>,
    rows: [f32; ACTOR_SLOTS],
    alpha: [Option<f32>; ACTOR_SLOTS],
    requested: [Option<bool>; ACTOR_SLOTS],
    writes: [bool; ACTOR_SLOTS],
}

impl Feedback {
    // +110 belongs to the model task, independently of the HP and the
    // entity's visibility. It persists until 0x509ade, reaction OVER,
    // a replacement or 0x4f4530 (revive).
    pub(in crate::openpal3::combat) fn set_model(&mut self, slot: usize, value: bool) {
        if let Some(models) = &mut self.models {
            models[slot] = value;
        }
    }

    pub(in crate::openpal3::combat) fn resume(&mut self, now: f32, models: [bool; ACTOR_SLOTS]) {
        self.now = now;
        self.models.get_or_insert(models);
    }

    pub(in crate::openpal3::combat) fn model_enabled(&self, slot: usize) -> bool {
        self.models.is_none_or(|models| models[slot])
    }

    #[cfg(test)]
    pub(in crate::openpal3::combat) fn begin(&mut self, now: f32, models: [bool; ACTOR_SLOTS]) {
        self.now = now;
        self.models = Some(models);
    }
    pub(in crate::openpal3::combat) fn pending(&self) -> usize {
        self.pending.len()
    }
    pub(in crate::openpal3::combat) fn occupied(&self) -> usize {
        self.pending.len() + self.live.len()
    }
    fn allocate(&self) -> Option<usize> {
        (0..GROUP_CAPACITY).find(|index| {
            !self.actors.contains(&Some(*index))
                && !self.pending.iter().any(|p| p.index == *index)
                && !self.live.iter().any(|n| n.source.index == *index)
        })
    }

    pub(in crate::openpal3::combat) fn claim(&mut self, slot: usize) {
        if self.actors[slot].is_none() {
            self.actors[slot] = self.allocate();
        }
    }
    pub(in crate::openpal3::combat) fn release(&mut self, slot: usize) {
        self.actors[slot] = None;
    }
    pub(in crate::openpal3::combat) fn index(&self, slot: usize) -> Option<usize> {
        self.actors[slot]
    }

    fn queue(&mut self, slot: usize, value: Value) {
        let Some(models) = &self.models else { return };
        if matches!(value, Value::Hp(..) | Value::Heal(_)) && !models[slot] {
            return;
        }
        let Some(index) = self.allocate() else { return };
        self.pending.push(Pending {
            index,
            slot,
            start: self.now,
            value,
        });
    }
    pub(super) fn miss(&mut self, slot: usize) {
        self.queue(slot, Value::Miss);
    }
    pub(super) fn dodge(&mut self, slot: usize) {
        self.queue(slot, Value::Dodge);
    }
    // 0x4f3e20 -> 0x4f3c20. Harmful conditions start group 10 with
    // no numeric task or RNG draw. The caller checks immunities first.
    pub(super) fn condition(&mut self, slot: usize, number: usize, hp: i32) {
        if hp > 0 && matches!(number,1..=5|7|9|11|13..=19) {
            self.queue(slot, Value::Condition);
        }
    }
    // 0x4f3e20 clears all of 14..23 before writing any member.
    // Number 23 queues a restore even when the old flag was already zero.
    pub(super) fn opacity(&mut self, slot: usize, hidden: bool, enabled: bool) {
        if self.models.is_some() && enabled {
            self.requested[slot] = Some(hidden);
            self.queue(slot, Value::Opacity(hidden));
        }
    }

    pub(super) fn clear_exclusive(&mut self, slot: usize, number: usize, enabled: bool) {
        if (14..=23).contains(&number) {
            self.opacity(slot, false, enabled);
            if number == 23 {
                self.opacity(slot, true, enabled);
            }
        }
    }

    pub(in crate::openpal3::combat) fn tracks_opacity(&self, slot: usize, hidden: bool) -> bool {
        self.requested[slot] == Some(hidden)
    }

    pub(super) fn barrier(&mut self, slot: usize) {
        self.queue(slot, Value::Barrier);
    }
    // 0x4f2c70 clips a cure to the missing HP only inside the
    // successful group 6 allocation. 4102 uses the return as its price.
    // A calculation without an arena assumes the ordinary visible case.
    pub(in crate::openpal3::combat) fn hp_will_display(&self, slot: usize) -> bool {
        self.models
            .is_none_or(|models| models[slot] && self.allocate().is_some())
    }

    pub(super) fn hp(&mut self, slot: usize, delta: i32, headroom: i32, react: bool) {
        self.queue(
            slot,
            if delta > 0 {
                Value::Heal(delta.min(headroom))
            } else {
                Value::Hp(delta, react)
            },
        );
    }
    pub(super) fn money(&mut self, slot: usize, delta: i32) {
        if delta < 0 {
            self.queue(slot, Value::Money(delta));
        }
    }
    pub(super) fn gu(&mut self, slot: usize) {
        self.queue(slot, Value::Gu);
    }
    #[cfg(test)]
    pub(in crate::openpal3::combat) fn rows(&self) -> [f32; ACTOR_SLOTS] {
        self.rows
    }

    pub(in crate::openpal3::combat) fn labels(&self) -> impl Iterator<Item = Label> + '_ {
        self.live
            .iter()
            .filter(|n| !matches!(n.source.value, Value::Condition | Value::Opacity(_)))
            .map(|number| number.label(self.now))
    }
    fn start(
        &mut self,
        range: Range<usize>,
        capacity: usize,
        rng: &mut CombatRng,
        mut position: impl FnMut(usize, bool) -> Vec3,
    ) -> Vec<(usize, bool)> {
        let mut reactions = Vec::new();
        // A group is released on the scan after its callback first set
        // state 4. No extra draw on the last, fully transparent frame.
        self.live.retain_mut(|n| {
            if !range.contains(&n.source.index) {
                return true;
            }
            if n.done {
                return false;
            }
            if n.fade.is_none() {
                n.done = f64::from(self.now) - f64::from(n.source.start)
                    > f64::from(n.source.value.duration());
            }
            true
        });
        self.pending.sort_unstable_by_key(|p| p.index);
        let begin = self.pending.partition_point(|p| p.index < range.start);
        let end = self.pending.partition_point(|p| p.index < range.end);
        for source in self.pending.drain(begin..end).take(capacity) {
            let slot = source.slot;
            let value = source.value;
            let miss = matches!(value, Value::Miss | Value::Dodge);
            let mut anchor = position(slot, miss || value.text());
            if matches!(value, Value::Condition | Value::Opacity(_)) {
                let fade = if let Value::Opacity(hidden) = value {
                    Some(OpacityRestore::new(source.start, hidden))
                } else {
                    reactions.push((slot, false));
                    None
                };
                self.live.push(Number {
                    source,
                    anchor,
                    row: 0,
                    random: 0,
                    done: fade.is_none(),
                    fade,
                });
                continue;
            }
            // 0x4f2eef adds 0x4fee60 to group 6 before the numeric
            // callback. Only the first scan of that group can interrupt
            // an actor. A reflected blow passes a zero animation flag.
            if matches!(value, Value::Hp(delta, true) if delta < 0) {
                reactions.push((slot, false));
            }
            if value == Value::Dodge {
                reactions.push((slot, true));
            }
            let row = if miss {
                anchor.y += 80.;
                0
            } else {
                anchor.y = 50.;
                self.rows[slot] += 10.;
                self.rows[slot].round_ties_even() as i32
            };
            let random = (rng.next_u15() & 31) as i32;
            self.live.push(Number {
                source,
                anchor,
                row,
                random,
                fade: None,
                done: f64::from(self.now) - f64::from(source.start) > f64::from(value.duration()),
            });
        }
        self.live.sort_unstable_by_key(|n| n.source.index);
        self.writes.fill(false);
        for task in &mut self.live {
            let Some(fade) = &mut task.fade else { continue };
            if !range.contains(&task.source.index) {
                continue;
            }
            let slot = task.source.slot;
            let current = self.alpha[slot].unwrap_or(1.);
            if let Some(&(on, value)) = fade.advance_to(self.now, current).last() {
                self.alpha[slot] = on.then_some(value);
                self.writes[slot] = true;
            }
            task.done = fade.finished();
        }
        reactions
    }
    pub(in crate::openpal3::combat) fn end_frame(&mut self, delta: f64) {
        // 0x503cf0 is called once after the actor pass. A row over 160
        // clamps without decaying during that same call.
        for row in &mut self.rows {
            *row = if *row > 160. {
                160.
            } else {
                ((-30.0_f64).mul_add(delta, f64::from(*row)) as f32).max(0.)
            };
        }
    }
}

impl BattleState {
    pub(in crate::openpal3::combat) fn scan_feedback(
        &mut self,
        arena: &BattleArena,
        range: Range<usize>,
        capacity: usize,
    ) -> anyhow::Result<Vec<(usize, bool)>> {
        if self.feedback.requested.iter().any(Option::is_some) {
            for slot in 0..ACTOR_SLOTS {
                if self.feedback.requested[slot].is_some()
                    && let Some(ctl) = arena
                        .actor(slot)
                        .and_then(RoleController::get_role_controller)
                {
                    self.feedback.alpha[slot] = ctl.inner::<RoleController>().model_alpha();
                }
            }
        }
        let reactions = self
            .feedback
            .start(range, capacity, &mut self.rng, |slot, rest| {
                let origin = arena.rest_positions[slot].unwrap_or_else(|| Vec3::new(0., 0., 0.));
                if rest {
                    origin
                } else {
                    arena
                        .actor(slot)
                        .map_or(origin, |e| e.transform().borrow().position())
                }
            });
        for (slot, &write) in self.feedback.writes.iter().enumerate() {
            if write
                && let Some(ctl) = arena
                    .actor(slot)
                    .and_then(RoleController::get_role_controller)
                && !ctl
                    .inner::<RoleController>()
                    .set_model_alpha(self.feedback.alpha[slot])
            {
                anyhow::bail!("Cannot change opacity on slot {slot}");
            }
        }
        Ok(reactions)
    }

    // 0x4f3380 / 0x4f33d0 pass 1 in the display argument. Ordinary
    // MP and Qi costs, item effects and the Qi award for getting hit pass 0.
    pub(super) fn display_drain(&mut self, slot: usize, request: i32, mp: bool) {
        let v = &mut self.actors[slot].as_mut().unwrap().vitals;
        if request == 0 || !v.enabled || (mp && v.invulnerable && request > 0) {
            return;
        }
        let before = v.current;
        let value = if mp {
            v.change_mp(request);
            Value::Mp(v.current.mp.wrapping_sub(before.mp))
        } else {
            v.change_qi(request);
            Value::Qi(v.current.qi.wrapping_sub(before.qi))
        };
        self.feedback.queue(slot, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value as Json, json};

    fn state(seed: u32) -> BattleState {
        let mut actors = std::array::from_fn(|_| None);
        for (slot, hp, qi, mp) in [(0, 300, 100, 500), (5, 1400, 0, 180)] {
            actors[slot] = Some(PhysicalActor::new(
                20,
                Attributes {
                    hp,
                    qi,
                    mp,
                    ..Default::default()
                },
                Resources { hp, qi, mp },
            ));
        }
        let mut b = BattleState::new(actors, Opening::Normal, seed, 100);
        b.rng = CombatRng::new(seed);
        b
    }

    fn origin(slot: usize, rest: bool) -> Vec3 {
        Vec3::new(slot as f32, 3., if rest { 10. } else { 0. })
    }

    #[test]
    fn lower_group_hole_delays_draw_and_keeps_the_original_dispatch_time() {
        let mut b = state(61);
        b.feedback.begin(0., [true; ACTOR_SLOTS]);
        b.feedback.claim(5);
        b.feedback.claim(10);
        b.feedback.release(5);
        b.apply_hp_packet(0, -30, 10);
        b.feedback.miss(5);
        assert!(b.feedback.start(2..256, 256, &mut b.rng, origin).is_empty());
        assert_eq!(b.rng.draws(), 1);
        let label = b.feedback.labels().next().unwrap();
        assert_eq!(
            (label.position.y, label.position.z, label.offset),
            (83., 10., [-3, 16])
        );
        b.feedback.begin(0.25, [true; ACTOR_SLOTS]);
        assert_eq!(
            b.feedback.start(0..256, 256, &mut b.rng, origin),
            [(0, false)]
        );
        assert_eq!(b.rng.draws(), 2);
        let label = b.feedback.labels().next().unwrap();
        assert_eq!(
            (label.position.y, label.position.z, label.offset),
            (50., 0., [-4, 2])
        );
        b.feedback.hp(5, -2, 0, true);
        assert!(b.feedback.start(0..256, 0, &mut b.rng, origin).is_empty());
        assert_eq!(b.rng.draws(), 2);
        assert_eq!(b.feedback.occupied(), 2);
        b.feedback.hp(5, -4, 0, false);
        b.feedback.hp(5, 0, 0, true);
        assert!(b.feedback.start(0..256, 256, &mut b.rng, origin).is_empty());
        assert_eq!(b.rng.draws(), 4);
    }

    #[test]
    #[ignore = "requires PAL3_FEEDBACK_ORACLE from tools/pal3_feedback_probe.py"]
    fn native_feedback_groups_numbers_fade_spacing_lifetime_and_rng() {
        let data = std::fs::read(std::env::var("PAL3_FEEDBACK_ORACLE").unwrap()).unwrap();
        let all: Json = serde_json::from_slice(&data).unwrap();
        let mut checked = [0usize; 3];
        for (case, r) in all["cases"].as_array().unwrap().iter().enumerate() {
            checked[0] += 1;
            let mut b = state(r["seed"].as_u64().unwrap() as u32);
            let step = r["step"].as_f64().unwrap();
            let mut visible = [true; ACTOR_SLOTS];
            for (j, frame) in r["frames"].as_array().unwrap().iter().enumerate() {
                checked[1] += 1;
                let now = (j as f64 * step) as f32;
                b.feedback.begin(now, visible);
                for op in r["ops"][j.to_string()].as_array().into_iter().flatten() {
                    let slot = op[1].as_u64().unwrap() as usize;
                    let delta = op[2].as_i64().unwrap() as i32;
                    match op[0].as_str().unwrap() {
                        "hp" => {
                            b.apply_hp_packet(slot, delta, 5);
                        }
                        "qi" => b.display_drain(slot, delta, false),
                        "mp" => b.display_drain(slot, delta, true),
                        "money" => {
                            b.money += delta;
                            b.feedback.money(slot, delta);
                        }
                        "visible" => {
                            visible[slot] = delta != 0;
                            b.feedback.begin(now, visible);
                        }
                        "shield" => b.actor_mut_for_test(slot).vitals.money_shield = delta != 0,
                        "guard" => b.actor_mut_for_test(slot).vitals.defending = delta != 0,
                        "condition" => {
                            b.apply_party_condition(slot, delta as usize, true);
                        }
                        "gu" => b.feedback.gu(slot),
                        "miss" => b.feedback.miss(slot),
                        "dodge" => b.feedback.dodge(slot),
                        "barrier" => b.feedback.barrier(slot),
                        s => panic!("bad op {s}"),
                    }
                }
                let draw0 = b.rng.draws();
                b.feedback
                    .start(0..GROUP_CAPACITY, GROUP_CAPACITY, &mut b.rng, origin);
                b.feedback.end_frame(step);
                let rows = b.feedback.rows();
                let labels: Vec<_> = b
                    .feedback
                    .live
                    .iter()
                    .filter(|n| !matches!(n.source.value, Value::Condition | Value::Opacity(_)))
                    .map(|n| {
                        let label = n.label(now);
                        let arg = match n.source.value {
                            Value::Hp(v, _)
                            | Value::Heal(v)
                            | Value::Qi(v)
                            | Value::Mp(v)
                            | Value::Money(v) => v,
                            Value::Gu => 1,
                            _ => 0,
                        };
                        json!([
                            n.source.index,
                            n.source.slot,
                            arg,
                            label.offset[0],
                            label.offset[1],
                            u32::from_le_bytes(label.color)
                        ])
                    })
                    .collect();
                checked[2] += labels.len();
                assert_eq!(frame[5], json!(labels), "case {case} frame {j}");
                assert_eq!(frame[0], draw0);
                assert_eq!(frame[1], b.rng.draws());
                assert_eq!(frame[2], b.rng.state());
                assert_eq!(frame[3], b.feedback.occupied(), "case {case} frame {j}");
                assert_eq!(
                    [rows[0], rows[5]],
                    serde_json::from_value::<[f32; 2]>(frame[4].clone()).unwrap(),
                    "case {case} frame {j}"
                );
            }
        }
        assert_eq!(checked, [56, 3862, 26138]);
    }
}
