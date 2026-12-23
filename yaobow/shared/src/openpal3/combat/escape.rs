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
