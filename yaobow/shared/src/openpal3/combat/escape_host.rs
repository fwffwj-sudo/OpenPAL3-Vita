//! Both halves of 0x10b use task group 20. 0x5137f0 sees the previous
//! group's retirement before the meter update. 0x4fca80 then scans groups
//! by slot, followed by the actor tasks (0x5099a0) for this frame.
use super::*;
use crate::openpal3::{
    combat::{
        commands::escape::EscapeEvent, movement::ActorTravel, reaction_presentation::idle_clip,
        timeline::READY_THRESHOLD, weapons::ESCAPE_CLIP,
    },
    scene::RoleAnimationRepeatMode,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Task {
    Prepare,
    Charging,
    Charged,
    Attempt,
    Rolling,
    Leaving,
    Released,
    Retired,
}

#[derive(Clone, Copy)]
struct Group {
    id: ActionId,
    source: usize,
    task: Task,
    acquired: bool,
}

#[derive(Default)]
pub(super) struct EscapePresentation {
    groups: Vec<Option<Group>>,
    walk: [Option<ActorTravel>; 5],
    resume: [bool; 5],
    pub(super) leaving: bool,
    pub(super) published: bool,
}

impl EscapePresentation {
    pub(super) fn group_count(&self) -> usize {
        self.groups
            .iter()
            .flatten()
            .filter(|g| g.task != Task::Retired)
            .count()
    }

    pub(super) fn pending(&self) -> bool {
        self.groups.iter().any(Option::is_some) || self.walk.iter().any(Option::is_some)
    }

    pub(super) fn owns(&self, source: usize) -> bool {
        self.groups
            .iter()
            .flatten()
            .any(|g| g.source == source && g.acquired)
    }

    pub(super) fn moving(&self, slot: usize) -> bool {
        self.walk.get(slot).is_some_and(Option::is_some)
    }

    pub(super) fn interrupt(&mut self, slot: usize) {
        if self.moving(slot) {
            self.resume[slot] = true;
        }
    }

    fn insert(&mut self, id: ActionId, source: usize, task: Task) {
        let group = Some(Group {
            id,
            source,
            task,
            acquired: false,
        });
        if let Some(slot) = self.groups.iter_mut().find(|g| g.is_none()) {
            *slot = group;
        } else {
            self.groups.push(group);
        }
    }

    fn forget(&mut self, id: ActionId) {
        for slot in &mut self.groups {
            if slot.is_some_and(|group| group.id == id) {
                *slot = None;
            }
        }
    }
}

impl BattlePresentationHost {
    pub(in crate::openpal3::combat) fn block_escape(&mut self, blocked: bool) {
        self.commands.set_escape_blocked(blocked);
    }

    pub(super) fn scan_escape_orders(&mut self, report: &mut PresentationHostStep) -> Result<()> {
        for slot in &mut self.escape.groups {
            if let Some(group) = slot.filter(|g| g.task == Task::Retired) {
                self.commands.finish_escape_group(group.id, true);
                *slot = None;
            }
        }
        for event in self.commands.advance_escape_orders() {
            use EscapeEvent::*;
            match event {
                Prepare { id, source } => self.escape.insert(id, source, Task::Prepare),
                Attempt { id, source } => self.escape.insert(id, source, Task::Attempt),
                Notice { source, success } => report.escape_notices.push((source, success)),
                Cancelled { id, .. } => self.escape.forget(id),
                Finished { success, .. } => {
                    // +78=4 is published once. 4f7910 does not wait for
                    // friends still travelling or for a new victory banner.
                    if success && !self.escape.published {
                        self.escape.published = true;
                        report.escaped = true;
                        self.turns_allowed = false;
                        self.ui.cancel();
                        self.commands.set_running(false);
                    }
                }
                Depart { .. } => bail!("Departure during escape command scan"),
            }
        }
        Ok(())
    }

    fn escape_pose(&mut self, slot: usize, preparing: bool) -> Result<()> {
        let actor = self
            .commands
            .battle()
            .actor(slot)
            .context("Missing escape actor")?;
        let entity = self.arena.actor(slot).context("Missing escape entity")?;
        let controller = RoleController::get_role_controller(entity.clone())
            .context("Missing escape controller")?;
        let role = controller.inner::<RoleController>();
        let clip = if preparing {
            ESCAPE_CLIP
        } else {
            idle_clip(slot, actor)
        };
        if !role.try_play_anim(clip, RoleAnimationRepeatMode::Loop) {
            bail!("Missing escape animation {clip} for slot {slot}");
        }
        self.guard_idle_playback[slot] = None;
        self.idle_reactions[slot] = None;
        self.reaction_playback[slot] = None;
        Ok(())
    }

    fn begin_departure(&mut self, source: usize, slots: [bool; ACTOR_SLOTS]) -> Result<()> {
        self.escape.leaving = true;
        self.ui.cancel();
        for (slot, active) in slots.into_iter().enumerate().take(5) {
            if !active {
                continue;
            }
            if slot != source {
                self.commands.leave_for_escape(slot);
                self.clear_actor_presentations(slot)?;
                if slot == 0 {
                    self.protection_pose = None;
                }
            }
            self.guard_idle_playback[slot] = None;
            self.escape.resume[slot] = false;
            let entity = self.arena.actor(slot).context("Missing departing actor")?;
            self.escape.walk[slot] = Some(ActorTravel::for_escape(entity, slot)?);
        }
        Ok(())
    }

    fn release_escape(&mut self, group: &mut Group) -> Result<()> {
        let slot = group.source;
        group.task = Task::Released;
        group.acquired = false;
        if self.actor_tasks[slot].is_idle()
            && self.idle_reactions[slot].is_none()
            && self
                .commands
                .battle()
                .actor(slot)
                .is_some_and(|a| a.vitals.enabled && !a.vitals.removed)
        {
            self.escape_pose(slot, false)?;
        }
        Ok(())
    }

    pub(super) fn scan_escape_groups(
        &mut self,
        delta: f64,
        report: &mut PresentationHostStep,
    ) -> Result<()> {
        // Use the first free group slot. A second 6114 target can acquire a
        // released owner later in this scan, never earlier in the same scan.
        for index in 0..self.escape.groups.len() {
            let Some(mut group) = self.escape.groups[index].take() else {
                continue;
            };
            let slot = group.source;
            let dead =
                self.commands.battle().actor(slot).is_none_or(|a| {
                    !a.vitals.enabled || a.vitals.removed || a.vitals.current.hp <= 0
                });
            if group.task == Task::Released {
                group.task = Task::Retired;
            } else {
                if !group.acquired {
                    let busy = self.revivals[slot].is_some()
                        || self.escape.owns(slot)
                        || self.casts[slot].is_some()
                        || self.guards[slot].is_some()
                        || self.melees[slot].is_some()
                        || (slot == 0 && self.commands.battle().protection_owns_actor());
                    if busy {
                        self.escape.groups[index] = Some(group);
                        continue;
                    }
                    group.acquired = true;
                }
                let idle = self.actor_tasks[slot].is_idle()
                    && self.idle_reactions[slot].is_none()
                    && !self.escape.moving(slot);
                match group.task {
                    Task::Prepare if dead => self.release_escape(&mut group)?,
                    Task::Prepare if idle => {
                        self.escape_pose(slot, true)?;
                        group.task = Task::Charging;
                        report.escape_preparations.push(slot);
                    }
                    Task::Charging if dead => self.release_escape(&mut group)?,
                    Task::Charging if idle => {
                        // 0x50f4c0 does not wait for an MV3 marker. The very
                        // first visit only starts z19. Poll +24/+2e thereafter.
                        let battle = self.commands.battle();
                        let meter = battle
                            .timeline()
                            .meter(slot)
                            .context("Missing escape meter")?;
                        if meter.action >= READY_THRESHOLD
                            || !meter.preparing
                            || !(5..ACTOR_SLOTS).any(|i| {
                                battle
                                    .actor(i)
                                    .is_some_and(|a| a.vitals.enabled && !a.vitals.removed)
                            })
                        {
                            group.task = Task::Charged;
                        }
                    }
                    Task::Charged if idle || dead => self.release_escape(&mut group)?,
                    Task::Attempt | Task::Rolling => {
                        if group.task == Task::Attempt && !self.commands.trigger_escape(group.id) {
                            continue;
                        }
                        group.task = Task::Rolling;
                        for event in self.commands.poll_escape_attempt(group.id, idle) {
                            match event {
                                EscapeEvent::Notice { source, success } => {
                                    report.escape_notices.push((source, success));
                                    if !success {
                                        self.release_escape(&mut group)?;
                                    }
                                }
                                EscapeEvent::Depart { source, slots, .. } => {
                                    self.begin_departure(source, slots)?;
                                    group.task = Task::Leaving;
                                    if !slots[source] {
                                        self.release_escape(&mut group)?;
                                    }
                                }
                                EscapeEvent::Cancelled { id, .. } => self.escape.forget(id),
                                _ => bail!("Unexpected escape order in group scan"),
                            }
                        }
                    }
                    Task::Leaving if idle || dead => self.release_escape(&mut group)?,
                    _ => {}
                }
            }
            self.escape.groups[index] = Some(group);
        }
        for slot in 0..5 {
            if self.escape.walk[slot].is_none()
                || !self.actor_tasks[slot].is_idle()
                || self.idle_reactions[slot].is_some()
            {
                continue;
            }
            let moving = self.escape.walk[slot].as_mut().unwrap();
            if std::mem::take(&mut self.escape.resume[slot]) {
                moving.reinitialize()?;
            }
            let enabled = self
                .commands
                .battle()
                .actor(slot)
                .is_some_and(|a| a.vitals.enabled && !a.vitals.removed);
            let step = moving.advance(delta, enabled)?;
            report.escape_travel.push((slot, step));
            if step.finished {
                self.escape.walk[slot] = None
            }
        }
        Ok(())
    }
}
