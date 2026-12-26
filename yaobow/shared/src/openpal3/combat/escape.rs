//! 0x10b. Both the ordinary order and each successful 6114 target go
//! through 0x515200 and 0x5155d0. Group 20 has two different middle tasks.
//! Actor ownership and animation completion are supplied by the host.

use super::{ACTOR_SLOTS, ActionId, BattleCommands, CommandError, READY_THRESHOLD};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::openpal3::combat) enum EscapeEvent {
    Prepare {
        id: ActionId,
        source: usize,
    },
    Attempt {
        id: ActionId,
        source: usize,
    },
    Notice {
        source: usize,
        success: bool,
    },
    Depart {
        id: ActionId,
        source: usize,
        slots: [bool; ACTOR_SLOTS],
    },
    Finished {
        id: ActionId,
        source: usize,
        success: bool,
    },
    Cancelled {
        id: ActionId,
        source: usize,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    DeniedItem,
    Queued,
    Preparing,
    Prepared,
    WaitingForAttempt,
    Rolling,
    Moving,
    Failed,
    Complete(bool),
    Invalid,
}

#[derive(Clone, Copy)]
struct Order {
    id: ActionId,
    source: usize,
    phase: Phase,
}

#[derive(Clone, Copy)]
enum Scan {
    Orders,
    Attempt(ActionId),
    #[cfg(test)]
    All,
}

#[derive(Default)]
pub(super) struct EscapeState {
    blocked: bool, // config + 0x50
    orders: Vec<Order>,
}

impl BattleCommands {
    pub(in crate::openpal3::combat) fn set_escape_blocked(&mut self, blocked: bool) {
        self.escape.blocked = blocked;
    }

    pub(in crate::openpal3::combat) fn escape_busy(&self, source: usize) -> bool {
        self.escape
            .orders
            .iter()
            .any(|order| order.source == source && order.phase != Phase::DeniedItem)
    }

    fn push_escape(&mut self, source: usize, phase: Phase) -> Result<ActionId, CommandError> {
        if !self.active {
            return Err(CommandError::NotActive);
        }
        if source >= 5 || self.battle.actor(source).is_none() {
            return Err(CommandError::NotReady);
        }
        if self.queue.iter().flatten().count() + self.escape.orders.len() >= self.queue.len() {
            return Err(CommandError::QueueFull);
        }
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(CommandError::IdExhausted)?;
        let id = ActionId(self.next_id);
        self.escape.orders.push(Order { id, source, phase });
        if phase == Phase::Queued {
            self.battle.escape_preparation[source] = true;
        }
        Ok(id)
    }

    pub(in crate::openpal3::combat) fn queue_escape(
        &mut self,
        source: usize,
    ) -> Result<ActionId, CommandError> {
        if !self.active {
            return Err(CommandError::NotActive);
        }
        if self.source_busy(source) {
            return Err(CommandError::Busy);
        }
        // 0x4dcaff blocks a manual order under 16 (禁). Repeating a
        // captured order can instead be interrupted later at 0x51548d.
        if !self.ready_actors().any(|slot| slot == source)
            || self.battle.actor(source).unwrap().item_sealed()
        {
            return Err(CommandError::NotReady);
        }
        let id = self.push_escape(source, Phase::Queued)?;
        self.remember_escape(source);
        Ok(id)
    }

    pub(super) fn repeat_escape(&mut self, source: usize) -> Result<ActionId, CommandError> {
        self.push_escape(source, Phase::Queued)
    }

    /// Invoke once per target already admitted by the item effect. Packet
    /// +0xc retains this index but neither escape callback uses it to roll.
    pub(in crate::openpal3::combat) fn queue_ghost_escape(
        &mut self,
        source: usize,
        target: usize,
    ) -> Result<ActionId, CommandError> {
        if target >= ACTOR_SLOTS {
            return Err(CommandError::NotReady);
        }
        if self.escape.blocked {
            // 0x4f1fdf emits group 26 directly. No 0x10b or RNG draw.
            return self.push_escape(source, Phase::DeniedItem);
        }
        let id = self.push_escape(source, Phase::Queued)?;
        self.battle.escape_forced = true;
        Ok(id)
    }

    /// The first eligible visit to task 0x500d50 arms the roll. A success
    /// while busy re-enters the same task next frame, including its RNG draw.
    pub(in crate::openpal3::combat) fn trigger_escape(&mut self, id: ActionId) -> bool {
        let Some(order) = self.escape.orders.iter_mut().find(|o| o.id == id) else {
            return false;
        };
        if order.phase != Phase::WaitingForAttempt {
            return false;
        }
        order.phase = Phase::Rolling;
        true
    }

    pub(in crate::openpal3::combat) fn finish_escape_group(
        &mut self,
        id: ActionId,
        valid: bool,
    ) -> bool {
        let Some(order) = self.escape.orders.iter_mut().find(|o| o.id == id) else {
            return false;
        };
        order.phase = match (valid, order.phase) {
            (
                false,
                Phase::Preparing
                | Phase::WaitingForAttempt
                | Phase::Rolling
                | Phase::Moving
                | Phase::Failed,
            ) => Phase::Invalid,
            (true, Phase::Preparing) => Phase::Prepared,
            (true, Phase::Moving) => Phase::Complete(true),
            (true, Phase::Failed) => Phase::Complete(false),
            _ => return false,
        };
        true
    }

    pub(in crate::openpal3::combat) fn cancel_escape_for(&mut self, source: usize) {
        if self.escape_busy(source) {
            self.escape
                .orders
                .retain(|o| o.source != source || o.phase == Phase::DeniedItem);
            self.battle.escape_preparation[source] = false;
            let timeline = self.battle.timeline_mut();
            timeline.reset_progress(source);
            timeline.hold_actor(source, false);
        }
    }

    /// 0x5137f0 scans the command array before the action meter advances.
    pub(in crate::openpal3::combat) fn advance_escape_orders(&mut self) -> Vec<EscapeEvent> {
        self.advance_escape_steps(Scan::Orders, [false; ACTOR_SLOTS])
    }

    /// 0x500d50 belongs to the later group scan. Do not re-poll another
    /// command when one actor is busy, even if the two share a source.
    pub(in crate::openpal3::combat) fn poll_escape_attempt(
        &mut self,
        id: ActionId,
        idle: bool,
    ) -> Vec<EscapeEvent> {
        self.advance_escape_steps(Scan::Attempt(id), [idle; ACTOR_SLOTS])
    }

    #[cfg(test)]
    pub(in crate::openpal3::combat) fn advance_escapes(
        &mut self,
        idle: [bool; ACTOR_SLOTS],
    ) -> Vec<EscapeEvent> {
        self.advance_escape_steps(Scan::All, idle)
    }

    fn advance_escape_steps(&mut self, scan: Scan, idle: [bool; ACTOR_SLOTS]) -> Vec<EscapeEvent> {
        use EscapeEvent::*;
        let mut events = Vec::new();
        let blocked = self.escape.blocked;
        let forced = self.battle.escape_forced;
        let battle = &mut self.battle;
        let mut departing: Option<(usize, [bool; ACTOR_SLOTS])> = None;
        self.escape.orders.retain_mut(|order| {
            let Order { id, source, phase } = *order;
            match scan {
                Scan::Orders if phase == Phase::Rolling => return true,
                Scan::Attempt(which) if id != which || phase != Phase::Rolling => return true,
                _ => {}
            }
            if phase == Phase::DeniedItem {
                events.push(Notice {
                    source,
                    success: false,
                });
                return false;
            }
            if departing.is_some_and(|(owner, slots)| source != owner && slots[source]) {
                events.push(Cancelled { id, source });
                return false;
            }
            // Lethal damage resets the meter. 0x515200 consults that reset
            // after group completion; +225 can still carry the order through.
            let Some(actor) = battle.actor(source) else {
                events.push(Cancelled { id, source });
                return false;
            };
            let sealed = actor.item_sealed();
            if phase == Phase::Invalid {
                let timeline = battle.timeline_mut();
                timeline.reset_progress(source);
                timeline.hold_actor(source, false);
                events.push(Cancelled { id, source });
                return false;
            }
            match phase {
                Phase::Queued => {
                    let speed = actor.effective_attributes().speed;
                    let timeline = battle.timeline_mut();
                    if !forced && timeline.meter(source).unwrap().ready < READY_THRESHOLD {
                        timeline.hold_actor(source, false);
                        events.push(Cancelled { id, source });
                        return false;
                    }
                    let rate = speed.wrapping_mul(8).wrapping_add(20) as u8;
                    timeline.begin_action(source, rate);
                    if forced {
                        timeline.set_progress(source, 0, READY_THRESHOLD, true);
                    } else if sealed {
                        timeline.reset_progress(source);
                    }
                    timeline.hold_actor(source, false);
                    order.phase = Phase::Preparing;
                    events.push(Prepare { id, source });
                }
                Phase::Preparing | Phase::Prepared => {
                    let done = phase == Phase::Prepared;
                    // 0x5153b0 tests the enabled flag, not current HP.
                    if done
                        && !(5..ACTOR_SLOTS).any(|slot| {
                            battle
                                .actor(slot)
                                .is_some_and(|a| a.vitals.enabled && !a.vitals.removed)
                        })
                    {
                        events.push(Cancelled { id, source });
                        return false;
                    }
                    let meter = *battle.timeline().meter(source).unwrap();
                    if done && (forced || meter.action >= READY_THRESHOLD) {
                        battle.timeline_mut().hold_actor(source, true);
                        order.phase = Phase::WaitingForAttempt;
                        events.push(Attempt { id, source });
                    } else {
                        // 0x51548d checks 16 (禁), not 15 (封). Other
                        // interruption paths can already have reset progress.
                        if !forced && sealed {
                            battle.timeline_mut().reset_progress(source);
                            battle.timeline_mut().hold_actor(source, false);
                        }
                        if done && !battle.timeline().meter(source).unwrap().preparing {
                            events.push(Notice {
                                source,
                                success: false,
                            });
                            events.push(Cancelled { id, source });
                            return false;
                        }
                    }
                }
                Phase::Rolling => {
                    let Some(roll) = battle.roll_player_escape(source) else {
                        // 0x500e04 returns without marking this task finished.
                        return true;
                    };
                    let success = (roll || forced) && !blocked;
                    events.push(Notice { source, success });
                    if !success {
                        order.phase = Phase::Failed;
                    } else if idle[source] {
                        let slots = std::array::from_fn(|slot| {
                            // 0x4ed010 checks occupancy and enabled. The frame
                            // normally calls 0x4f7880 before reaching this task.
                            slot < 5 && battle.actor(slot).is_some_and(|a| a.vitals.enabled)
                        });
                        let timeline = battle.timeline_mut();
                        timeline.set_paused(true);
                        for (slot, &included) in slots.iter().enumerate() {
                            if slot != source && included {
                                timeline.hold_actor(slot, true);
                                timeline.reset_progress(slot);
                            }
                        }
                        order.phase = Phase::Moving;
                        departing = Some((source, slots));
                        events.push(Depart { id, source, slots });
                    }
                }
                Phase::Complete(success) => {
                    let timeline = battle.timeline_mut();
                    timeline.reset_progress(source);
                    if !success {
                        timeline.hold_actor(source, false);
                    }
                    events.push(Finished {
                        id,
                        source,
                        success,
                    });
                    return false;
                }
                Phase::WaitingForAttempt | Phase::Moving | Phase::Failed => {}
                Phase::DeniedItem | Phase::Invalid => unreachable!(),
            }
            true
        });
        if let Some((owner, slots)) = departing {
            self.escape.orders.retain(|order| {
                if owner != order.source && slots[order.source] && order.phase != Phase::DeniedItem
                {
                    events.push(Cancelled {
                        id: order.id,
                        source: order.source,
                    });
                    false
                } else {
                    true
                }
            });
        }
        battle.escape_preparation = [false; 5];
        for order in &self.escape.orders {
            if matches!(
                order.phase,
                Phase::Queued | Phase::Preparing | Phase::Prepared
            ) {
                battle.escape_preparation[order.source] = true;
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::{EscapeEvent::*, *};
    use crate::openpal3::{
        combat::{
            battle::{BattleState, PhysicalActor},
            timeline::Opening,
        },
        states::stats::{Attributes, Resources},
    };

    const IDLE: [bool; ACTOR_SLOTS] = [true; ACTOR_SLOTS];

    fn fixture(seed: u32, level: i32, luck: i32, speed: i32) -> BattleCommands {
        fixture_with_hp(seed, level, luck, speed, 300)
    }

    fn fixture_with_hp(seed: u32, level: i32, luck: i32, speed: i32, hp: i32) -> BattleCommands {
        let make = |level, luck, speed| {
            PhysicalActor::new(
                level,
                Attributes {
                    hp: 300,
                    speed,
                    luck,
                    ..Default::default()
                },
                Resources {
                    hp: 300,
                    ..Default::default()
                },
            )
        };
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(make(level, luck, speed));
        actors[0].as_mut().unwrap().vitals.current.hp = hp;
        actors[1] = Some(make(10, 6, 8));
        actors[10] = Some(make(10, 6, 3));
        BattleCommands::new(BattleState::new(actors, Opening::PartyReady, seed, 0))
    }

    fn arm(cmd: &mut BattleCommands, id: ActionId) {
        assert_eq!(cmd.advance_escapes(IDLE), [Prepare { id, source: 0 }]);
        assert!(cmd.finish_escape_group(id, true));
        assert!(!cmd.trigger_escape(id));
        cmd.battle
            .timeline_mut()
            .set_progress(0, 0, READY_THRESHOLD, true);
        assert_eq!(cmd.advance_escapes(IDLE), [Attempt { id, source: 0 }]);
        assert!(cmd.trigger_escape(id));
        assert!(!cmd.trigger_escape(id));
    }

    #[test]
    fn manual_escape_preserves_progress_and_requires_both_readiness_and_group_completion() {
        for (speed, rate) in [(3, 44), (8, 84), (30, 4)] {
            let mut c = fixture(1, 10, 6, speed);
            c.battle
                .timeline_mut()
                .set_progress(0, READY_THRESHOLD, 103, false);
            let id = c.queue_escape(0).unwrap();
            assert!(!c.is_ready(0));
            assert_eq!(c.queue_escape(0), Err(CommandError::Busy));
            assert_eq!(c.advance_escapes(IDLE), [Prepare { id, source: 0 }]);
            let meter = c.battle.timeline().meter(0).unwrap();
            assert_eq!(
                (meter.ready, meter.action, meter.action_rate),
                (0, 103, rate)
            );
            assert!(meter.preparing && !meter.held());
            assert!(c.finish_escape_group(id, true));
            assert!(c.advance_escapes(IDLE).is_empty());
            c.battle.timeline_mut().set_progress(0, 0, 11500, true);
            assert_eq!(c.advance_escapes(IDLE), [Attempt { id, source: 0 }]);
            assert!(c.battle.timeline().meter(0).unwrap().held());
            assert!(c.advance_escapes(IDLE).is_empty());
            assert_eq!(c.battle.rng().draws(), 0);
        }
    }

    #[test]
    fn ghost_water_repeats_per_target_but_story_rejection_posts_only_notices() {
        for blocked in [true, false] {
            let mut c = fixture(1, 10, 6, 8);
            c.set_escape_blocked(blocked);
            c.battle.timeline_mut().reset_progress(0);
            let a = c.queue_ghost_escape(0, 8).unwrap();
            let b = c.queue_ghost_escape(0, 10).unwrap();
            assert_ne!(a, b);
            let first = c.advance_escapes(IDLE);
            if blocked {
                assert_eq!(
                    first,
                    [Notice {
                        source: 0,
                        success: false
                    }; 2]
                );
                assert_eq!(c.battle.rng().draws(), 0);
                assert!(!c.escape_busy(0));
                assert!(!c.battle.escape_forced);
                assert_eq!(c.battle.timeline().meter(0).unwrap().action, 0);
                continue;
            }
            assert_eq!(
                first,
                [Prepare { id: a, source: 0 }, Prepare { id: b, source: 0 }]
            );
            assert_eq!(
                c.battle.timeline().meter(0).unwrap().action,
                READY_THRESHOLD
            );
            for id in [a, b] {
                assert!(c.finish_escape_group(id, true));
                assert_eq!(c.advance_escapes(IDLE), [Attempt { id, source: 0 }]);
                assert!(c.trigger_escape(id));
                let e = c.advance_escapes(IDLE);
                assert_eq!(
                    e[0],
                    Notice {
                        source: 0,
                        success: true
                    }
                );
                assert!(matches!(e[1], Depart { id: current, source: 0, .. } if current == id));
            }
            assert_eq!(c.battle.rng().draws(), 2);
            for id in [a, b] {
                assert!(c.finish_escape_group(id, true));
                assert_eq!(
                    c.advance_escapes(IDLE),
                    [Finished {
                        id,
                        source: 0,
                        success: true
                    }]
                );
                assert!(!c.finish_escape_group(id, true));
            }
            assert!(!c.escape_busy(0));
        }
    }

    #[test]
    fn roll_precedes_force_and_final_story_veto_and_only_positive_chance_draws() {
        for (level, luck, force, blocked, success, draws) in [
            (10, 6, false, false, true, 1),
            (10, 6, true, true, false, 1),
            (8, 9, false, false, false, 0),
            (8, 9, true, false, true, 0),
            (8, 9, true, true, false, 0),
        ] {
            let mut c = fixture(1, level, luck, 8);
            let id = if force {
                c.queue_ghost_escape(0, 10)
            } else {
                c.queue_escape(0)
            }
            .unwrap();
            arm(&mut c, id);
            c.set_escape_blocked(blocked);
            let e = c.advance_escapes(IDLE);
            assert_eq!(e[0], Notice { source: 0, success });
            assert_eq!(e.len(), 1 + usize::from(success));
            assert_eq!(c.battle.rng().draws(), draws);
            assert!(c.finish_escape_group(id, true));
            assert_eq!(
                c.advance_escapes(IDLE),
                [Finished {
                    id,
                    source: 0,
                    success
                }]
            );
            let m = c.battle.timeline().meter(0).unwrap();
            assert_eq!(
                (m.ready, m.action, m.preparing, m.held()),
                (0, 0, false, success)
            );
            assert!(c.advance_escapes(IDLE).is_empty());
        }
    }

    #[test]
    fn repeated_positive_rolls_wait_for_idle_then_clear_other_party_orders() {
        let mut c = fixture(1, 10, 6, 8);
        let id = c.queue_escape(0).unwrap();
        arm(&mut c, id);
        let other = c.queue_escape(1).unwrap();
        let mut busy = IDLE;
        busy[0] = false;
        assert_eq!(
            c.advance_escapes(busy),
            [
                Notice {
                    source: 0,
                    success: true
                },
                Prepare {
                    id: other,
                    source: 1
                },
            ]
        );
        assert_eq!(
            c.advance_escapes(busy),
            [Notice {
                source: 0,
                success: true
            }]
        );
        let slots = std::array::from_fn(|i| i < 2);
        assert_eq!(
            c.advance_escapes(IDLE),
            [
                Notice {
                    source: 0,
                    success: true
                },
                Depart {
                    id,
                    source: 0,
                    slots
                },
                Cancelled {
                    id: other,
                    source: 1
                },
            ]
        );
        assert_eq!(c.battle.rng().draws(), 3);
        assert!(c.battle.timeline().paused());
        let ally = c.battle.timeline().meter(1).unwrap();
        assert_eq!((ally.ready, ally.action, ally.held()), (0, 0, true));
        assert!(!c.battle.timeline().meter(10).unwrap().held());
        assert!(!c.escape_busy(1));
    }

    #[test]
    fn interrupted_escape_releases_after_the_prepare_group_without_a_roll() {
        let mut c = fixture(1, 10, 6, 8);
        let id = c.queue_escape(0).unwrap();
        assert_eq!(c.advance_escapes(IDLE), [Prepare { id, source: 0 }]);
        c.battle.timeline_mut().reset_progress(0);
        assert!(c.advance_escapes(IDLE).is_empty());
        assert!(c.finish_escape_group(id, true));
        assert_eq!(
            c.advance_escapes(IDLE),
            [
                Notice {
                    source: 0,
                    success: false
                },
                Cancelled { id, source: 0 },
            ]
        );
        assert_eq!(c.battle.rng().draws(), 0);
        assert!(!c.escape_busy(0));
        assert!(!c.trigger_escape(id));
    }

    #[test]
    fn only_the_active_group_polls_its_attempt_and_may_cancel_the_other_source() {
        let mut c = fixture(1, 10, 6, 8);
        let first = c.queue_escape(0).unwrap();
        let second = c.queue_escape(1).unwrap();
        assert_eq!(
            c.advance_escape_orders(),
            [
                Prepare {
                    id: first,
                    source: 0
                },
                Prepare {
                    id: second,
                    source: 1
                },
            ]
        );
        for (source, id) in [first, second].into_iter().enumerate() {
            assert!(c.finish_escape_group(id, true));
            c.battle
                .timeline_mut()
                .set_progress(source, 0, READY_THRESHOLD, true);
        }
        assert_eq!(
            c.advance_escape_orders(),
            [
                Attempt {
                    id: first,
                    source: 0
                },
                Attempt {
                    id: second,
                    source: 1
                },
            ]
        );
        assert!(c.trigger_escape(first));
        assert!(c.poll_escape_attempt(second, true).is_empty());
        assert!(c.trigger_escape(second));
        assert!(c.advance_escape_orders().is_empty());
        assert_eq!(c.battle.rng().draws(), 0);
        assert_eq!(
            c.poll_escape_attempt(first, false),
            [Notice {
                source: 0,
                success: true
            }]
        );
        assert!(c.advance_escape_orders().is_empty());
        assert_eq!(c.battle.rng().draws(), 1);
        let slots = std::array::from_fn(|s| s < 2);
        assert_eq!(
            c.poll_escape_attempt(second, true),
            [
                Notice {
                    source: 1,
                    success: true
                },
                Depart {
                    id: second,
                    source: 1,
                    slots
                },
                Cancelled {
                    id: first,
                    source: 0
                },
            ]
        );
        assert!(c.poll_escape_attempt(first, true).is_empty());
        assert!(c.poll_escape_attempt(second, true).is_empty());
        assert!(c.finish_escape_group(second, true));
        assert!(c.poll_escape_attempt(second, true).is_empty());
        assert_eq!(
            c.advance_escape_orders(),
            [Finished {
                id: second,
                source: 1,
                success: true
            },]
        );
        assert_eq!(c.battle.rng().draws(), 2);
    }

    #[test]
    fn fire_tick_clears_a_charged_escape_but_ghost_water_still_dispatches_living_allies() {
        for forced in [false, true] {
            for hp in [1, 300] {
                let mut c = fixture_with_hp(1, 10, 6, 8, hp);
                assert!(c.battle.set_poison(0, 3, true).unwrap());
                let id = if forced {
                    c.queue_ghost_escape(0, 10)
                } else {
                    c.queue_escape(0)
                }
                .unwrap();
                assert_eq!(c.advance_escapes(IDLE), [Prepare { id, source: 0 }]);
                c.battle
                    .timeline_mut()
                    .set_progress(0, 0, READY_THRESHOLD, true);
                assert!(c.battle.escape_preparation[0]);
                let ticks = c.battle.process_turn_effects(0).unwrap();
                assert_eq!(ticks[0].requested_hp_change, -15);
                assert_eq!(ticks[0].hp_change, -hp.min(15));
                let meter = c.battle.timeline().meter(0).unwrap();
                assert_eq!((meter.ready, meter.action, meter.preparing), (0, 0, false));
                c.battle.normalize_resources();
                assert!(c.advance_escapes(IDLE).is_empty());
                assert!(c.finish_escape_group(id, true));
                if forced {
                    assert_eq!(c.advance_escapes(IDLE), [Attempt { id, source: 0 }]);
                    assert!(c.trigger_escape(id));
                    let slots = std::array::from_fn(|s| s == 1 || (s == 0 && hp > 15));
                    assert_eq!(
                        c.advance_escapes(IDLE),
                        [
                            Notice {
                                source: 0,
                                success: true
                            },
                            Depart {
                                id,
                                source: 0,
                                slots
                            },
                        ]
                    );
                    assert_eq!(c.battle.rng().draws(), 1);
                } else {
                    assert_eq!(
                        c.advance_escapes(IDLE),
                        [
                            Notice {
                                source: 0,
                                success: false
                            },
                            Cancelled { id, source: 0 },
                        ]
                    );
                    assert_eq!(c.battle.rng().draws(), 0);
                }
                assert!(!c.battle.escape_preparation[0]);
            }
        }
    }

    #[test]
    fn fire_damage_after_the_attempt_begins_no_longer_cancels_escape() {
        let mut c = fixture(1, 10, 6, 8);
        let id = c.queue_escape(0).unwrap();
        arm(&mut c, id);
        assert!(!c.battle.escape_preparation[0]);
        assert!(c.battle.set_poison(0, 3, true).unwrap());
        assert_eq!(c.battle.process_turn_effects(0).unwrap()[0].hp_change, -15);
        let meter = c.battle.timeline().meter(0).unwrap();
        assert_eq!(
            (meter.action, meter.preparing, meter.held()),
            (READY_THRESHOLD, true, true)
        );
        assert!(matches!(
            c.advance_escapes(IDLE).last(),
            Some(Depart { .. })
        ));
    }

    #[test]
    fn cancellation_does_not_convert_a_stale_escape_signal_into_a_new_order() {
        let mut c = fixture(1, 10, 6, 8);
        let id = c.queue_escape(0).unwrap();
        arm(&mut c, id);
        c.cancel_escape_for(0);
        let new = c.queue_ghost_escape(0, 10).unwrap();
        assert_ne!(id, new);
        assert!(!c.finish_escape_group(id, true));
        assert_eq!(c.advance_escapes(IDLE), [Prepare { id: new, source: 0 }]);
        assert!(c.finish_escape_group(new, false));
        assert_eq!(c.advance_escapes(IDLE), [Cancelled { id: new, source: 0 }]);
        assert_eq!(c.battle.rng().draws(), 0);
    }
}
