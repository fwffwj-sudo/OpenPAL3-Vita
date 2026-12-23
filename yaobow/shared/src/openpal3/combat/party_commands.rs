//! PC manual selection, quick attack and command history. A backup is the
//! 44-byte selection, never the allocated queue handle or the live task.
#[cfg(test)]
#[path = "party_command_tests.rs"]
mod tests;

use super::{
    ACTOR_SLOTS, ActionId, AttackMarkers, BattleCommands, CastKind, CommandError, CommandKind,
    PendingSpell, SpellTargets,
};
use crate::openpal3::{
    combat::tactics::{TacticShortcuts, TacticsMenu},
    loaders::stats::StatsData,
    states::magic::MagicState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Attack,
    Cast(u32),
    Item(u32),
    Defend,
    Escape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selection {
    choice: Choice,
    anchor: Option<usize>,
    mask: [bool; ACTOR_SLOTS],
}

impl Selection {
    fn new(choice: Choice, anchor: Option<usize>) -> Self {
        Self {
            choice,
            anchor,
            mask: [false; ACTOR_SLOTS],
        }
    }

    fn cast(choice: Choice, targets: SpellTargets) -> Self {
        match targets {
            SpellTargets::Single(slot) => Self::new(choice, Some(slot)),
            SpellTargets::Group(mask) => Self {
                choice,
                anchor: None,
                mask,
            },
        }
    }

    fn targets(self, scope: u8) -> SpellTargets {
        if matches!(scope, 1 | 3)
            && let Some(slot) = self.anchor
        {
            SpellTargets::Single(slot)
        } else {
            SpellTargets::Group(self.mask)
        }
    }

    fn attack(battle: &super::BattleState, source: usize, target: usize) -> Self {
        if battle.single_weapon(source) {
            Self::new(Choice::Attack, Some(target))
        } else {
            let bits = battle.attack_mask(source, target);
            Self::cast(
                Choice::Attack,
                SpellTargets::Group(std::array::from_fn(|i| bits & (1 << i) != 0)),
            )
        }
    }
}

/// 0x512580 clears the 1024 queue cells, stopping immediately before
/// +16098. History survives a battle in this session. The AI's force
/// flags are separate and are reset by 0x4d9360 on every entry.
#[derive(Clone, Copy, Default)]
pub(in crate::openpal3::combat) struct PartySession {
    previous: [Option<Selection>; 5],
}

pub(super) struct Manual {
    previous: [Option<Selection>; 5],
    force: [bool; 5],
    repeat: [bool; 5],
    quick: [bool; 5],
}

impl Default for Manual {
    fn default() -> Self {
        Self {
            previous: [None; 5],
            force: [true; 5],
            repeat: [false; 5],
            quick: [false; 5],
        }
    }
}

impl Manual {
    fn save(&mut self, source: usize, order: Selection) {
        self.previous[source] = Some(order);
        self.force[source] = false;
    }
    pub(super) fn replacement(&mut self) {
        self.force.fill(true);
    }
}

pub(in crate::openpal3::combat) enum ManualStep {
    Prompt,
    Continue(Option<ActionId>),
}

impl BattleCommands {
    pub(in crate::openpal3::combat) fn restore_session(&mut self, session: PartySession) {
        self.manual.previous = session.previous;
        self.manual.replacement();
    }

    pub(in crate::openpal3::combat) fn party_session(&self) -> PartySession {
        PartySession {
            previous: self.manual.previous,
        }
    }

    pub(in crate::openpal3::combat) fn shortcuts(&mut self, input: TacticShortcuts) {
        for source in 0..5 {
            if self.battle.actor(source).is_none() {
                continue;
            }
            if input.clear {
                self.battle.tactics[source].cancel_auto();
            }
            if input.repeat || input.quick {
                self.manual.quick[source] = input.quick;
                self.manual.repeat[source] = input.repeat;
            }
        }
    }

    pub(in crate::openpal3::combat) fn confirm_tactics(
        &mut self,
        source: usize,
        menu: TacticsMenu,
    ) -> Result<Option<ActionId>, CommandError> {
        if source >= 5 || !self.ready_actors().any(|i| i == source) {
            return Err(CommandError::NotReady);
        }
        let (settings, consume) = menu.confirm();
        let id = if consume {
            Some(self.insert_command(source, source, CommandKind::Confirm)?)
        } else {
            None
        };
        self.battle.tactics[source] = settings;
        Ok(id)
    }

    pub(super) fn remember_melee(&mut self, source: usize, target: usize) {
        if source < 5 {
            self.manual
                .save(source, Selection::attack(&self.battle, source, target));
        }
    }

    pub(super) fn remember_cast(
        &mut self,
        source: usize,
        id: u32,
        targets: SpellTargets,
        item: bool,
    ) {
        self.manual.save(
            source,
            Selection::cast(
                if item {
                    Choice::Item(id)
                } else {
                    Choice::Cast(id)
                },
                targets,
            ),
        );
    }

    pub(super) fn remember_defense(&mut self, source: usize) {
        if source < 5 {
            self.manual
                .save(source, Selection::new(Choice::Defend, None));
        }
    }

    pub(super) fn remember_escape(&mut self, source: usize) {
        self.manual
            .save(source, Selection::new(Choice::Escape, None));
    }

    pub(super) fn sword_chosen(&mut self, source: usize) {
        // 0x10d clears the force flag but leaves the previous packet intact.
        self.manual.force[source] = false;
    }

    /// 0x513988..0x513b17 after the common 0x4f7fc0 draw. A failed F
    /// falls through to R or the prompt. R consumes all five R flags even
    /// on failure. The flags for other actors' quick attacks survive.
    pub(in crate::openpal3::combat) fn manual_step(
        &mut self,
        source: usize,
        rest: [bool; ACTOR_SLOTS],
        magic: &MagicState,
        data: &StatsData,
    ) -> Result<ManualStep, CommandError> {
        if std::mem::take(&mut self.manual.quick[source])
            && let Some(id) = self.fallback(source, true, rest)?
        {
            return Ok(ManualStep::Continue(Some(id)));
        }
        if !self.manual.repeat[source] {
            return Ok(ManualStep::Prompt);
        }
        self.manual.repeat.fill(false);
        let id = match self.manual.previous[source] {
            None => self.fallback(source, false, rest)?,
            Some(order) => self.repeat_selection(source, order, rest, magic, data)?,
        };
        Ok(ManualStep::Continue(id))
    }

    /// 0x4d8f20 writes a single anchor into the backup even for a row
    /// weapon and even if 0x4d9740 rejects a hidden or displaced target.
    fn fallback(
        &mut self,
        source: usize,
        save: bool,
        rest: [bool; ACTOR_SLOTS],
    ) -> Result<Option<ActionId>, CommandError> {
        let Some(target) = self.battle.fallback_attack_target() else {
            return Ok(None);
        };
        self.battle.tactics[source].attack = false;
        if save {
            self.manual
                .save(source, Selection::new(Choice::Attack, Some(target)));
        }
        if self.battle.actor(target).unwrap().fire_hidden() || !rest[target] {
            return Ok(None);
        }
        let selected = Selection::attack(&self.battle, source, target);
        self.replay_attack(source, selected)
    }

    fn replay_attack(
        &mut self,
        source: usize,
        selection: Selection,
    ) -> Result<Option<ActionId>, CommandError> {
        let Some(target) = selection
            .anchor
            .or_else(|| selection.mask.iter().position(|&on| on))
        else {
            return Ok(None);
        };
        let id = self.insert_command(source, target, CommandKind::Attack)?;
        let slot = self.find(id)?;
        let cmd = self.queue[slot].as_mut().unwrap();
        cmd.markers = Some(AttackMarkers::NATIVE);
        cmd.target_was_dying = self
            .battle
            .actor(target)
            .is_some_and(|a| a.vitals.enabled && a.vitals.current.hp <= 0);
        cmd.retained_anchor = selection.anchor.is_some();
        cmd.attack_mask = if selection.anchor.is_some() {
            1 << target
        } else {
            selection
                .mask
                .iter()
                .enumerate()
                .fold(0, |bits, (i, &on)| bits | (u16::from(on) << i))
        };
        Ok(Some(id))
    }

    // 0x4d9130 checks resources and retargets the backup in place.
    // It deliberately does not clear AI[source] after a forced retarget.
    fn repeat_selection(
        &mut self,
        source: usize,
        mut order: Selection,
        rest: [bool; ACTOR_SLOTS],
        magic: &MagicState,
        data: &StatsData,
    ) -> Result<Option<ActionId>, CommandError> {
        let force = self.manual.force[source];
        match order.choice {
            Choice::Defend => self
                .insert_command(source, source, CommandKind::Defend)
                .map(Some),
            Choice::Escape => {
                // Escapes live in the separate group-20 driver.
                self.repeat_escape(source)?;
                Ok(None)
            }
            Choice::Attack => {
                let (anchor, rebuild) =
                    self.battle
                        .repeat_attack_target(order.anchor, order.mask, force);
                if rebuild {
                    order = anchor.map_or_else(
                        || Selection::new(Choice::Attack, None),
                        |target| Selection::attack(&self.battle, source, target),
                    );
                    self.manual.previous[source] = Some(order);
                }
                self.replay_attack(source, order)
            }
            Choice::Item(id) => {
                let Some(item) = data.item(id) else {
                    return self.fallback(source, false, rest);
                };
                let Some(targets) = self
                    .battle
                    .item_bag
                    .usable_item(id)
                    .then(|| {
                        self.battle.repeat_item_targets(
                            source,
                            item,
                            order.anchor,
                            order.mask,
                            force,
                        )
                    })
                    .flatten()
                else {
                    return self.fallback(source, false, rest);
                };
                (order.anchor, order.mask) = targets;
                self.manual.previous[source] = Some(order);
                self.insert_item_command(source, id, order.targets(item.use_scope))
                    .map(Some)
            }
            Choice::Cast(id) => {
                let Some(spell) = data.magic(id) else {
                    return self.fallback(source, false, rest);
                };
                let Some(targets) = self.battle.repeat_spell_targets(
                    source,
                    spell,
                    magic,
                    order.anchor,
                    order.mask,
                    force,
                ) else {
                    return self.fallback(source, false, rest);
                };
                (order.anchor, order.mask) = targets;
                self.manual.previous[source] = Some(order);
                let skill = spell.kind == 0;
                let rank = if skill {
                    1
                } else {
                    self.battle
                        .party_magic()
                        .unwrap_or(magic)
                        .progress(source as i32, id)
                        .unwrap()
                        .level
                        .min(3)
                        + 1
                };
                self.insert_preselected_spell(
                    source,
                    id,
                    skill,
                    rank,
                    order.targets(spell.target_mode),
                )
                .map(Some)
            }
        }
    }

    pub(super) fn insert_preselected_spell(
        &mut self,
        source: usize,
        spell_id: u32,
        skill: bool,
        rank: u8,
        targets: SpellTargets,
    ) -> Result<ActionId, CommandError> {
        let id = self.insert_command(source, source, CommandKind::Spell)?;
        let slot = self.find(id)?;
        self.queue[slot].as_mut().unwrap().spell = Some(PendingSpell {
            profile: None,
            kind: if skill {
                CastKind::Skill
            } else {
                CastKind::Magic
            },
            spell_id,
            rank,
            targets,
            dispatch: Default::default(),
            presentation: None,
        });
        Ok(id)
    }
}
