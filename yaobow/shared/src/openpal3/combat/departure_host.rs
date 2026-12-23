//! Enemy group 21. The roll (+597) excludes new selections, but older
//! attacks still address the same slot until the walk writes +598.
use super::*;
use crate::openpal3::{combat::movement::ActorTravel, scene::RoleAnimationRepeatMode};

pub(super) enum Departure {
    Waiting,
    Acquired,
    Walking {
        travel: ActorTravel,
        interrupted: bool,
    },
    // An actor that died before the roll can start one task. 0x50f590
    // ends it early, leaving group 21 with no +598 to consume.
    Stranded,
    Dormant,
    Arrived,
    Cancelled,
    Released,
}

impl Departure {
    pub(super) fn walking(&self) -> bool {
        matches!(self, Self::Walking { .. })
    }

    pub(super) fn interrupt(&mut self) {
        if let Self::Walking { interrupted, .. } = self {
            *interrupted = true;
        }
    }

    pub(super) fn cancel(&mut self) {
        if !matches!(self, Self::Released | Self::Arrived) {
            *self = Self::Cancelled;
        }
    }
}

impl BattlePresentationHost {
    fn restore_departure_idle(&self, slot: usize) -> Result<()> {
        let entity = self.arena.actor(slot).context("Missing departing enemy")?;
        let controller =
            RoleController::get_role_controller(entity).context("Missing departure controller")?;
        if !controller
            .inner::<RoleController>()
            .try_play_anim("z1", RoleAnimationRepeatMode::Loop)
        {
            bail!("Missing departure idle for enemy {slot}");
        }
        Ok(())
    }

    pub(super) fn scan_departures(&mut self, delta: f64) -> Result<()> {
        use Departure::*;
        for slot in 5..ACTOR_SLOTS {
            let Some(mut stage) = self.departures[slot].take() else {
                continue;
            };
            if matches!(stage, Released) {
                continue;
            }
            let unowned = self.casts[slot].is_none()
                && self.melees[slot].is_none()
                && self.guards[slot].is_none();
            if matches!(stage, Waiting) && unowned {
                // 0x4fe550 waits for a protected owner and steals a soft one.
                match self.actor_tasks[slot].owner() {
                    Some((_, true)) => {}
                    Some((owner, false)) => {
                        self.actor_tasks[slot].release(owner).map_err(|e| {
                            anyhow::anyhow!("Cannot release departure owner: {e:?}")
                        })?;
                        self.reaction_playback[slot] = None;
                        self.idle_reactions[slot] = None;
                        stage = Acquired;
                    }
                    None => stage = Acquired,
                }
            }
            let idle =
                unowned && self.actor_tasks[slot].is_idle() && self.idle_reactions[slot].is_none();
            if matches!(stage, Acquired) && idle {
                let entity = self.arena.actor(slot).context("Missing departure model")?;
                stage = Walking {
                    travel: ActorTravel::for_departure(entity, slot)?,
                    interrupted: false,
                };
            }
            match &mut stage {
                Walking {
                    travel,
                    interrupted,
                } if idle => {
                    if std::mem::take(interrupted) {
                        travel.reinitialize()?;
                    }
                    let enabled = self
                        .commands
                        .battle()
                        .actor(slot)
                        .is_some_and(|a| a.vitals.enabled);
                    if travel.advance(delta, enabled)?.finished {
                        if self.commands.finish_enemy_departure(slot) {
                            self.arena
                                .actor(slot)
                                .context("Missing removed enemy")?
                                .set_visible(false);
                            stage = Arrived;
                        } else {
                            stage = Stranded;
                        }
                    }
                }
                Stranded if idle => {
                    self.restore_departure_idle(slot)?;
                    // The model stays at rest. The group remains until combat
                    // cleanup or slot replacement, even after its task retires.
                    stage = Dormant;
                }
                Arrived | Cancelled => {
                    if idle {
                        self.restore_departure_idle(slot)?;
                    }
                    stage = Released;
                }
                _ => {}
            }
            self.departures[slot] = Some(stage);
        }
        Ok(())
    }
}
