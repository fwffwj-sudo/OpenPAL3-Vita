//! Native 0x10d and 0x10e leave the normal cast-preparation path before
//! validating silence or spending a resource. The two groups hold different clocks.
use super::*;
use fileformats::pal3::gdb::MagicDefinition;

impl BattleCommands {
    pub(in crate::openpal3::combat) fn queue_party_sword(
        &mut self,
        source: usize,
        spell: &MagicDefinition,
    ) -> Result<ActionId, CommandError> {
        if !self.ready_actors().any(|slot| slot == source) {
            return Err(CommandError::NotReady);
        }
        let targets = self
            .battle
            .party_sword_targets(source, spell)
            .map_err(CommandError::Spell)?;
        let id = self.insert_technique(source, CastKind::Sword, spell.id, targets)?;
        self.sword_chosen(source);
        Ok(id)
    }

    fn insert_technique(
        &mut self,
        source: usize,
        kind: CastKind,
        spell_id: u32,
        targets: SpellTargets,
    ) -> Result<ActionId, CommandError> {
        let id = self.insert_command(source, source, CommandKind::Spell)?;
        let slot = self.find(id)?;
        self.queue[slot].as_mut().unwrap().spell = Some(PendingSpell {
            profile: None,
            kind,
            spell_id,
            rank: 0,
            targets,
            dispatch: Default::default(),
            presentation: None,
        });
        Ok(id)
    }

    /// 0x513fd0, 0x514870, 0x514d60. Check once. In particular a later status
    /// change during magic preparation must never upgrade the saved action.
    pub(super) fn try_combine(
        &mut self,
        slot: usize,
        command: PendingCommand,
        events: &mut Vec<CommandEvent>,
    ) -> Result<bool, CommandError> {
        if command.source >= 5 || command.started || self.battle.combinations.is_empty() {
            return Ok(false);
        }
        let (action, original) = match command.spell {
            Some(spell) if matches!(spell.kind, CastKind::Skill | CastKind::Magic) => {
                (spell.spell_id, spell.targets)
            }
            None if command.kind == CommandKind::Attack => {
                // 0x513fd0 calls 0x4f7820 before 0x4eea70. A saved
                // single index remains valid even after that recipient
                // leaves. A column needs at least one valid member, but
                // 0x4f0360 then uses the first bit of the original mask.
                let anchor = (command.retained_anchor || self.battle.single_weapon(command.source))
                    .then_some(command.target);
                let mask = std::array::from_fn(|i| command.attack_mask & (1 << i) != 0);
                (
                    0,
                    anchor.map_or(SpellTargets::Group(mask), SpellTargets::Single),
                )
            }
            _ => return Ok(false),
        };
        let Some(spell_id) = self
            .battle
            .combinations
            .iter()
            .find(|rule| {
                self.battle
                    .party_combined_trigger(command.source, action, rule)
            })
            .map(|rule| rule.id)
        else {
            return Ok(false);
        };
        let source = command.source;
        // 0x515b20 allocates a new ID and the first free queue entry BEFORE
        // 0x515c50 drops the original. A lower entry waits for the next scan.
        let id = self.insert_technique(source, CastKind::Combined, spell_id, original)?;
        self.battle.timeline_mut().reset_progress(source);
        self.queue[slot] = None;
        events.push(CommandEvent::Combined {
            original: command.id,
            id,
            source,
            spell_id,
        });
        Ok(true)
    }

    pub(super) fn start_technique(
        &mut self,
        slot: usize,
        mut command: PendingCommand,
        mut spell: PendingSpell,
        events: &mut Vec<CommandEvent>,
    ) {
        let source = command.source;
        let targets = match spell.kind {
            CastKind::Combined => self
                .battle
                .combinations
                .iter()
                .find(|rule| rule.id == spell.spell_id)
                .and_then(|rule| self.battle.party_combined_targets(rule, spell.targets)),
            CastKind::Sword => {
                // 0x514610 consumes energy even if the presentation is later
                // cancelled. The native hit handler clears it a second time.
                let allies =
                    matches!(spell.targets, SpellTargets::Group(mask) if mask[..5].contains(&true));
                self.battle
                    .start_sword_release(allies)
                    .map(|(id, targets)| {
                        spell.spell_id = id;
                        targets
                    })
            }
            _ => unreachable!(),
        };
        let Some(targets) = targets else {
            self.queue[slot] = None;
            events.push(CommandEvent::SpellCancelled {
                id: command.id,
                reason: SpellCancelReason::Interrupted,
            });
            return;
        };
        spell.targets = targets;
        self.battle.timeline_mut().hold_actor(source, true);
        self.battle.timeline_mut().reset_progress(source);
        command.started = true;
        spell.dispatch = CastDispatch::Unclaimed;
        command.spell = Some(spell);
        self.queue[slot] = Some(command);
        events.push(CommandEvent::SpellReady {
            id: command.id,
            source,
            spell_id: spell.spell_id,
        });
    }

    /// 0x4db910 stops both ready and preparation progress, independently
    /// from 0x4db920 (one actor) and from a manual menu pause.
    pub(in crate::openpal3::combat) fn combination_active(&self) -> bool {
        self.queue.iter().flatten().any(|command| {
            command.started
                && command
                    .spell
                    .is_some_and(|spell| spell.kind == CastKind::Combined)
                // The retiring 0x514220 command releases both clocks
                // before 0x4db5c0, ahead of the final host report.
                && self.battle.timeline().meter(command.source).is_some_and(|m| m.held())
        })
    }

    pub(in crate::openpal3::combat) fn cast_kind(&self, id: ActionId) -> Option<CastKind> {
        Some(self.queue[self.find(id).ok()?]?.spell?.kind)
    }
}
