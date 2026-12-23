use crate::openpal3::{
    loaders::stats::StatsData,
    states::{
        inventory::InventoryState,
        magic::{MagicCatalogCursor, MagicGain, MagicState},
        persistent_state::PersistentState,
        stats::{Resources, StatsState},
    },
};

use super::{
    battle::BattleState, ending_exp::ExpCharacter, ending_gains::Gain, lifecycle::BattleOutcome,
    native_integer,
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeathCredit {
    pub source: i32,
    pub time: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementFailure {
    UnsupportedOutcome,
    UnsupportedActor,
    UnknownRole,
    UnknownItem,
    InvalidParameters,
    RosterChanged,
    StaleWorld,
}

impl std::fmt::Display for SettlementFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Battle settlement failed ({self:?})")
    }
}

impl std::error::Error for SettlementFailure {}

impl super::presentation_host::PresentationHostStep {
    /// 0x5137f0 dispatches throws, 0x4fc0a0 visits cast groups in
    /// allocation order, then 0x5099a0 visits model markers in slot order.
    /// Do not sort the cast callbacks by owner. Both the live and post-award
    /// bags must see each grant/removal before resolving the next stack index.
    fn inventory_after(
        &self,
        staged: &InventoryState,
    ) -> Result<Option<InventoryState>, SettlementFailure> {
        let mut next = None;
        for &id in &self.spent_items {
            let bag = next.get_or_insert_with(|| staged.clone());
            if bag.pearl_uses.remaining(id).is_some() {
                if !bag.pearl_uses.spend(id) {
                    return Err(SettlementFailure::StaleWorld);
                }
            } else if bag.contains(id) {
                // SCE-created rows with nonpositive counts are still addressable.
                bag.remove_one(id);
            } else {
                return Err(SettlementFailure::StaleWorld);
            }
        }
        for (_, cast) in &self.casts {
            let Some(effect) = cast.callback.as_ref().and_then(|cb| cb.effect.as_ref()) else {
                continue;
            };
            if let Some(id) = effect.consumed_item {
                let bag = next.get_or_insert_with(|| staged.clone());
                if !bag.contains(id) {
                    return Err(SettlementFailure::StaleWorld);
                }
                bag.remove_one(id);
            }
            // Group 28 and the theft report describe the same grant.
            if let Some((id, count)) = effect.stolen_item {
                next.get_or_insert_with(|| staged.clone())
                    .add_stack(id, count);
            }
        }
        for hit in self.melees.iter().flat_map(|(_, melee)| &melee.hits) {
            if let Some((id, count)) = hit.theft.and_then(|theft| theft.item) {
                next.get_or_insert_with(|| staged.clone())
                    .add_stack(id, count);
            }
            if let Some(loss) = hit.stack_loss {
                let bag = next.get_or_insert_with(|| staged.clone());
                if !bag.remove_matching_stack(loss.index, loss.id, loss.count) {
                    return Err(SettlementFailure::StaleWorld);
                }
            }
        }
        Ok(next)
    }

    pub(super) fn publish_live_inventory(
        &self,
        world: &mut PersistentState,
    ) -> Result<(), SettlementFailure> {
        if let Some(inventory) = self.inventory_after(world.inventory())? {
            let before = world.battle_fields();
            let mut after = before.clone();
            after.inventory = inventory;
            world.commit_battle_fields(&before, after)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BattleFields {
    pub stats: StatsState,
    pub magic: MagicState,
    pub inventory: InventoryState,
    pub money: i32,
    pub favor: [i32; 5],
    pub members: [bool; 5],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettlementReport {
    pub pending_experience: [i32; 5],
    pub applied_experience: [i32; 5],
    pub levels: [i32; 5],
    pub money_gained: i32,
    pub items: Vec<(u32, i32)>,
    /// First occurrence in final enemy-slot order. The save owner must
    /// still check membership against entries from previous battles.
    pub handbook_roles: Vec<u32>,
    pub learned_spells: Vec<(i32, u32)>,
    pub gains: Vec<Gain>,
    /// Values seen by group 23 after KO repair, with the original pending EXP.
    pub result_cards: [Option<ExpCharacter>; 5],
}

pub struct BattleSettlement {
    before: BattleFields,
    after: BattleFields,
    /// (world position at prepare, final battle position) for participants.
    formation: [Option<(u8, u8)>; 5],
    report: SettlementReport,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettlementPath {
    Victory,
    Defeat,
    Escape,
    Other,
}

impl BattleSettlement {
    /// 0x4f46d8 and 0x4f7b72 use +241 and +242. An enabled actor
    /// with +598 set still occupies a slot in both passes.
    pub fn victory_group_members(battle: &BattleState) -> [bool; 5] {
        std::array::from_fn(|role| battle.actor(role).is_some_and(|actor| actor.vitals.enabled))
    }

    /// Phase 2 requests all group 22 callbacks, then all group 24 callbacks,
    /// then the group 23 award. Cancellation flags do not release slots here.
    /// Phase 4 escape only needs the final slot.
    pub fn victory_reward_available(battle: &BattleState, occupied: usize) -> bool {
        let active = Self::victory_group_members(battle)
            .into_iter()
            .filter(|enabled| *enabled)
            .count();
        occupied.saturating_add(2 * active) < super::ending_group::GROUP_CAPACITY
    }

    /// Native phase 4 pays for enemies already defeated and immediately
    /// returns to the map. It is distinct from script result 4.
    pub(crate) fn prepare_escape(
        battle: &BattleState,
        state: &PersistentState,
        data: &StatsData,
        reward_group_available: bool,
    ) -> Result<Self, SettlementFailure> {
        Self::prepare_for(
            battle,
            state,
            data,
            SettlementPath::Escape,
            reward_group_available,
        )
    }

    /// 0x51571c can supersede an uncommitted group 25 defeat. Its
    /// inventory is already visible to 914, item use and skill payments.
    /// Reprice the escape against that bag, retaining the original world
    /// comparison for the single final commit.
    pub(crate) fn prepare_escape_after_defeat(
        &self,
        battle: &BattleState,
        state: &PersistentState,
        data: &StatsData,
        reward_group_available: bool,
    ) -> Result<Self, SettlementFailure> {
        if self.formation.iter().enumerate().any(|(i, slot)| {
            slot.is_some_and(|(from, _)| state.party().formation_slot(i as i32) != Some(from))
        }) {
            return Err(SettlementFailure::StaleWorld);
        }
        let mut scratch = state.clone();
        let mut fields = self.before.clone();
        fields.inventory = self.after.inventory.clone();
        scratch.commit_battle_fields(&self.before, fields)?;
        let mut plan = Self::prepare_escape(battle, &scratch, data, reward_group_available)?;
        plan.before = self.before.clone();
        Ok(plan)
    }

    /// Settlement after a native result. Ordinary escape uses its own path.
    /// Native reward-group allocation gates EXP application and loot, but not
    /// victory resource copyback. This method never changes the world or RNG.
    pub fn prepare(
        battle: &BattleState,
        state: &PersistentState,
        data: &StatsData,
        outcome: BattleOutcome,
        reward_group_available: bool,
    ) -> Result<Self, SettlementFailure> {
        let path = match outcome {
            BattleOutcome::Victory => SettlementPath::Victory,
            BattleOutcome::Defeat => SettlementPath::Defeat,
            BattleOutcome::Other => SettlementPath::Other,
        };
        Self::prepare_for(battle, state, data, path, reward_group_available)
    }

    fn prepare_for(
        battle: &BattleState,
        state: &PersistentState,
        data: &StatsData,
        path: SettlementPath,
        reward_group_available: bool,
    ) -> Result<Self, SettlementFailure> {
        let before = state.battle_fields();
        for role in 0..5 {
            if before.members[role] != battle.actor(role).is_some() {
                return Err(SettlementFailure::RosterChanged);
            }
            if let Some(actor) = battle.actor(role) {
                if actor.level != before.stats.character(role as i32).unwrap().level()
                    || actor.unsupported_equipment
                {
                    return Err(SettlementFailure::UnsupportedActor);
                }
                if !actor.experience_bonus_percent.is_finite()
                    || !actor.money_bonus_percent.is_finite()
                {
                    return Err(SettlementFailure::InvalidParameters);
                }
            }
        }
        let mut staged = state.clone();
        // 0x4ed800 runs on victory, escape and defeat. It checks presence
        // (+241), including KO actors, and copies +470 to world +306.
        let formation = std::array::from_fn(|role| {
            if path == SettlementPath::Other || !before.members[role] {
                return None;
            }
            Some((
                state.party().formation_slot(role as i32)?,
                battle.formation_slot(role)?,
            ))
        });
        if !staged
            .party_mut()
            .apply_battle_formation(formation.map(|slot| slot.map(|(_, to)| to)))
        {
            return Err(SettlementFailure::InvalidParameters);
        }
        // 0x4ed800 writes +568..+56d back beside formation, including
        // KO members. Outcome 4 bypasses both copies.
        if path != SettlementPath::Other {
            for (role, present) in before.members.iter().copied().enumerate() {
                if present {
                    staged
                        .stats_mut()
                        .set_battle_tactics(role, battle.tactics[role].to_world());
                }
            }
        }
        // Native 0x4ed8c0 repairs missing weapons for all saved characters
        // without running the menu's resource clamp. Defeat and absent
        // characters do not get a later 0x4ed680 resource copyback.
        for role in 0..5 {
            if staged.stats().character(role).unwrap().equipment()[5].is_none() {
                data.item(6603).ok_or(SettlementFailure::UnknownItem)?;
                let saved = staged.stats().character(role).unwrap().current();
                staged.stats_mut().set_equipment(role, 5, Some(6603), data);
                staged
                    .stats_mut()
                    .set_battle_resources(role as usize, saved);
            }
        }
        let mut report = SettlementReport {
            pending_experience: [0; 5],
            applied_experience: [0; 5],
            levels: std::array::from_fn(|role| {
                before.stats.character(role as i32).unwrap().level()
            }),
            money_gained: 0,
            items: Vec::new(),
            handbook_roles: Vec::new(),
            learned_spells: Vec::new(),
            gains: Vec::new(),
            result_cards: [None; 5],
        };
        if matches!(path, SettlementPath::Defeat | SettlementPath::Other) {
            // 0x4f7910, phase 6, result 4: 0x4ed870 copies only party HP.
            // Its local favor deduction is never exported by 0x4ed680.
            // The original transition into phase 6 remains unidentified.
            if path == SettlementPath::Other {
                for role in 0..5 {
                    if let Some(actor) = battle.actor(role) {
                        let mut resources = before.stats.character(role as i32).unwrap().current();
                        resources.hp = actor.vitals.current.hp.max(1);
                        staged.stats_mut().set_battle_resources(role, resources);
                    }
                }
            }
            // Both leave prior item transactions in place. Defeat does not
            // copy any battle resources.
            return Ok(Self {
                before,
                after: staged.battle_fields(),
                formation,
                report,
            });
        }
        // 0x4ed680 copies the battle spell book on both victory and
        // successful retreat, even if group 23 could not be allocated.
        // Rank changes below still require an enabled actor and that group.
        // 0x4ed680 includes a fallen Jing Tian and skips an absent one.
        // Switching away from 6603 writes zero, not the previous saved charge.
        if let Some(hero) = battle.actor(0) {
            let charge = hero.magic_sword_charge.map_or(0.0, |s| s.charge);
            staged.stats_mut().set_magic_sword_charge(charge);
        }
        if let Some(magic) = battle.party_magic() {
            staged.magic_mut().clone_from(magic);
        }
        let mut definitions = [None; 6];
        let mut total_exp = 0i32;
        let mut base_money = 0i32;
        let mut latest = None;
        for index in 0..6 {
            let Some(actor) = battle.actor(index + 5) else {
                continue;
            };
            if actor.unsupported_equipment {
                return Err(SettlementFailure::UnsupportedActor);
            }
            let role = actor.role_id.ok_or(SettlementFailure::UnknownRole)?;
            let definition = data
                .combat_role(role)
                .ok_or(SettlementFailure::UnknownRole)?;
            definitions[index] = Some(definition);
            // 0x4ed680 -> 0x40ee30 tests HP, not the flag used below for
            // rewards. This also runs on phase 4 and on reward-group failure.
            if actor.vitals.current.hp <= 0 && !report.handbook_roles.contains(&role) {
                report.handbook_roles.push(role);
            }
            if !actor.vitals.enabled {
                total_exp = total_exp.wrapping_add(definition.experience);
                base_money = base_money.wrapping_add(i32::from(definition.money));
                if path == SettlementPath::Victory
                    && let Some(credit) = actor.death_credit
                {
                    if !credit.time.is_finite() {
                        return Err(SettlementFailure::InvalidParameters);
                    }
                    if credit.time > latest.map_or(0.0, |c: DeathCredit| c.time) {
                        latest = Some(credit);
                    }
                }
            }
        }
        // 0x4fa930 uses the first latest-death tie and its same-time killer
        // cohort; it does not add an unconditional last-hit bonus.
        if let Some(credit) = latest {
            let mut cohort = 0i32;
            for (index, definition) in definitions.iter().enumerate() {
                let Some(definition) = definition else {
                    continue;
                };
                let actor = battle.actor(index + 5).unwrap();
                if actor
                    .death_credit
                    .is_some_and(|other| other.time >= credit.time && other.source == credit.source)
                {
                    cohort = cohort.wrapping_add(definition.experience);
                }
            }
            if let Some(pending) = usize::try_from(credit.source)
                .ok()
                .and_then(|role| report.pending_experience.get_mut(role))
            {
                *pending = cohort.wrapping_mul(3) / 10;
            }
        }
        let divisor = (0..5)
            .filter(|&role| {
                battle
                    .actor(role)
                    .is_some_and(|actor| actor.vitals.enabled && !actor.vitals.removed)
            })
            .count() as i32;
        let share = if divisor > 0 {
            total_exp / divisor
        } else {
            total_exp
        };
        for role in 0..5 {
            let Some(actor) = battle.actor(role) else {
                continue;
            };
            if actor.vitals.current.hp > 0 {
                let pending = report.pending_experience[role].wrapping_add(share);
                report.pending_experience[role] = native_integer(
                    (f64::from(pending)
                        * (100.0 + f64::from(actor.experience_bonus_percent))
                        * f64::from(0.01f32)) as f32,
                );
            }
        }
        let mut current: [Option<Resources>; 5] =
            std::array::from_fn(|role| battle.actor(role).map(|actor| actor.vitals.current));
        let mut maximum: [Option<Resources>; 5] =
            std::array::from_fn(|role| battle.actor(role).map(|actor| actor.vitals.maximum));
        if reward_group_available {
            // 0x4fa930 reuses the last successful catalog lookup between
            // recipients of this award pass, including the escape path.
            let mut cursor = MagicCatalogCursor::default();
            for role in 0..5 {
                let Some(actor) = battle.actor(role) else {
                    continue;
                };
                if !actor.vitals.enabled {
                    continue;
                }
                let experience = before
                    .stats
                    .character(role as i32)
                    .unwrap()
                    .experience()
                    .wrapping_add(report.pending_experience[role]);
                let level = data.level_for_experience(experience).max(actor.level);
                let delta = staged
                    .stats_mut()
                    .apply_battle_progress(role, experience, level)
                    .ok_or(SettlementFailure::InvalidParameters)?;
                report.applied_experience[role] = report.pending_experience[role];
                report.levels[role] = level;
                let leveled_up = level > actor.level;
                if leveled_up {
                    report.gains.push(Gain::Level {
                        role: role as i32,
                        level,
                    });
                    // Native ordinary battle level-up refills all three pools.
                    current[role] = Some(Resources {
                        hp: actor.vitals.maximum.hp.wrapping_add(delta[0]),
                        qi: actor.vitals.maximum.qi.wrapping_add(delta[1]),
                        mp: actor.vitals.maximum.mp.wrapping_add(delta[2]),
                    });
                    maximum[role] = current[role];
                }
                let learned = staged.magic_mut().victory_gains(
                    role as i32,
                    level,
                    data,
                    leveled_up,
                    &mut cursor,
                );
                for gain in learned {
                    report.gains.push(match gain {
                        MagicGain::Learned(spell) => {
                            report.learned_spells.push((role as i32, spell));
                            Gain::LearnedSpell {
                                role: role as i32,
                                spell,
                            }
                        }
                        MagicGain::Rank { spell, level } => Gain::SpellLevel {
                            role: role as i32,
                            spell,
                            level,
                        },
                    });
                }
            }
            if base_money > 0 {
                let bonus: f64 = (0..5)
                    .filter_map(|role| battle.actor(role))
                    .map(|actor| f64::from(actor.money_bonus_percent))
                    .sum();
                let money = base_money.wrapping_add(native_truncate(
                    f64::from(base_money) * bonus * f64::from(0.01f32),
                ));
                if money > 0 {
                    report.money_gained = money;
                }
            }
            for (index, definition) in definitions.iter().enumerate() {
                let Some(definition) = definition else {
                    continue;
                };
                let actor = battle.actor(index + 5).unwrap();
                if actor.vitals.enabled {
                    continue;
                }
                if definition.reward_item != 0 && definition.reward_item_count > 0 {
                    report.items.push((
                        definition.reward_item,
                        i32::from(definition.reward_item_count),
                    ));
                }
                if actor.extra_drop != 0 {
                    report.items.push((actor.extra_drop, 1));
                }
            }
            for role in 0..5 {
                let Some(actor) = battle.actor(role) else {
                    continue;
                };
                let mut spell_uses = [0; 6];
                for definition in data.magics().filter(|definition| {
                    matches!(definition.kind, 1..=3) && definition.usable_by[role]
                }) {
                    let Some(progress) = staged.magic().progress(role as i32, definition.id) else {
                        continue;
                    };
                    let group = if definition
                        .elements
                        .iter()
                        .filter(|&&element| element)
                        .count()
                        > 1
                    {
                        5
                    } else {
                        let Some(group) = [0, 1, 3, 2, 4]
                            .iter()
                            .position(|&element| definition.elements[element])
                        else {
                            continue;
                        };
                        group
                    };
                    spell_uses[group] += u16::from(progress.uses);
                }
                report.result_cards[role] = Some(ExpCharacter {
                    level: report.levels[role],
                    earned_experience: report.pending_experience[role],
                    current: current[role].unwrap(),
                    maximum: maximum[role].unwrap(),
                    spell_uses,
                    conditions: actor.poison.active,
                });
            }
        }
        for role in 0..5 {
            let Some(mut resources) = current[role] else {
                continue;
            };
            // 0x4f34e0 caps each protection bonus before the separate
            // victory KO deduction. Defeat has already returned above.
            let favor = before.favor[role]
                .saturating_add(battle.protection_favor[role])
                .clamp(0, 999);
            if battle.protection_favor[role] != 0 {
                staged.set_battle_favor(role, favor);
            }
            if path == SettlementPath::Victory && resources.hp <= 0 {
                resources.hp = 1;
                // 0x4ed870 repairs the battle record before 0x502430 reads
                // the gauges. Keep the actor and its EXP eligibility unchanged.
                if let Some(card) = &mut report.result_cards[role] {
                    card.current = resources;
                }
                if battle.actor(0).is_some() && role != 4 {
                    staged.set_battle_favor(role, favor.wrapping_sub(2).clamp(0, 999));
                }
            }
            // Native 0x4ed680 recomputes equipment maxima but retains the
            // copied current values even when they exceed those maxima.
            staged.stats_mut().set_battle_resources(role, resources);
        }
        staged.set_battle_money(battle.money().wrapping_add(report.money_gained));
        let mut after = staged.battle_fields();
        for &(id, count) in &report.items {
            // Both 0x4fb5d1 and 0x4fb67a call the bag vector directly.
            // Script grants additionally link pearls and equip weapons.
            data.item(id).ok_or(SettlementFailure::UnknownItem)?;
            after.inventory.add_stack(id, count);
        }
        Ok(Self {
            before,
            after,
            formation,
            report,
        })
    }

    pub fn report(&self) -> &SettlementReport {
        &self.report
    }

    /// 0x4fb370 publishes items before 0x4fca80 dispatches the remaining
    /// hit callbacks. The world itself remains unchanged until commit.
    pub fn install_staged_inventory(&self, battle: &mut BattleState, data: &StatsData) {
        battle.item_bag.load(&self.after.inventory, data);
    }

    /// Process only events after the award boundary. Inventory writes are
    /// immediate on PC, whereas the world wallet and party resources have
    /// already been copied by 0x4ed680. Keep the original conflict snapshot.
    pub fn apply_late_inventory(
        &mut self,
        step: &super::presentation_host::PresentationHostStep,
    ) -> Result<(), SettlementFailure> {
        if let Some(inventory) = step.inventory_after(&self.after.inventory)? {
            self.after.inventory = inventory;
        }
        Ok(())
    }

    pub fn commit(
        self,
        state: &mut PersistentState,
    ) -> Result<SettlementReport, SettlementFailure> {
        // Stage on the current party so an absent member's retained slot is
        // never rolled back. commit_battle_fields also checks membership.
        let mut party = state.party().clone();
        for (role, slot) in self.formation.iter().enumerate() {
            if let Some((from, _)) = slot
                && party.formation_slot(role as i32) != Some(*from)
            {
                return Err(SettlementFailure::StaleWorld);
            }
        }
        if !party.apply_battle_formation(self.formation.map(|slot| slot.map(|(_, to)| to))) {
            return Err(SettlementFailure::StaleWorld);
        }
        state.commit_battle_fields(&self.before, self.after)?;
        *state.party_mut() = party;
        state.record_encounter(std::array::from_fn(|index| {
            self.report.handbook_roles.get(index).copied()
        }));
        Ok(self.report)
    }
}

fn native_truncate(value: f64) -> i32 {
    if (-9223372036854775808.0..9223372036854775808.0).contains(&value) {
        value as i64 as i32
    } else {
        0
    }
}

#[cfg(test)]
#[path = "ending_flow.rs"]
mod ending_flow;

#[cfg(test)]
#[path = "ending_progression.rs"]
mod ending_progression;

#[cfg(test)]
#[path = "ending_late.rs"]
mod ending_late;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        combat::{
            battle::{AttackPattern, PhysicalActor},
            lifecycle::{BattleReturn, StoryBattleLifecycle},
            timeline::{ACTOR_SLOTS, Opening},
        },
        loaders::stats::test_data_with_combat_items,
        states::stats::Attributes,
    };
    use fileformats::pal3::gdb::{ItemDefinition, MagicDefinition, RoleDefinition};

    fn fixture() -> (PersistentState, BattleState, StatsData) {
        let data = test_data_with_combat_items(
            &[RoleDefinition {
                id: 706,
                experience: 100,
                money: 10,
                reward_item: 42,
                reward_item_count: 2,
                ..Default::default()
            }],
            &[],
            &[ItemDefinition {
                id: 6603,
                category: 11,
                ..Default::default()
            }],
        );
        let mut state = PersistentState::new("OpenPAL3".into());
        state.add_money(200);
        let mut actors = std::array::from_fn(|_| None);
        actors[0] = Some(PhysicalActor::new(
            1,
            state.stats().attributes(0, &data).unwrap(),
            Resources {
                hp: 10,
                qi: 3,
                mp: 5,
            },
        ));
        let mut enemy = PhysicalActor::new(
            1,
            Attributes {
                hp: 100,
                ..Default::default()
            },
            Resources {
                hp: 0,
                qi: 0,
                mp: 0,
            },
        );
        enemy.role_id = Some(706);
        enemy.vitals.enabled = false;
        enemy.death_credit = Some(DeathCredit {
            source: 0,
            time: 1.0,
        });
        actors[5] = Some(enemy);
        (
            state,
            BattleState::new(actors, Opening::PartyReady, 1, 123),
            data,
        )
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_TACTICS_TRACE from pal3_tactics_probe.py"]
    fn tactics_follow_ko_members_through_settlement_and_reentry() {
        use super::super::{
            CombatRng, commands::BattleCommands, setup::BattleSetup, tactics::Tactics,
        };
        use serde_json::{Value, json};
        let pc: Value = serde_json::from_slice(
            &std::fs::read(std::env::var("PAL3_TACTICS_TRACE").unwrap()).unwrap(),
        )
        .unwrap();
        let sample = pc["transfer"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["mask"] == json!([1, 1, 0, 0, 0]) && row["ko"] == 0)
            .unwrap();
        let initial: [[u8; 6]; 5] = serde_json::from_value(sample["initial"].clone()).unwrap();
        let changed: [[u8; 6]; 5] = serde_json::from_value(sample["changed"].clone()).unwrap();
        let data = load_settlement_data();
        let start = |world: &PersistentState| {
            BattleSetup::new(
                world.party(),
                world.stats(),
                &data,
                [Some(706), None, None, None, None, None],
                Opening::Normal,
                CombatRng::new(1),
                0,
            )
            .unwrap()
            .battle
        };
        // Old JSON lacks the six switches. It enables only support priority.
        let old = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
        assert!(old["stats"]["characters"][0].get("tactics").is_none());
        let mut world: PersistentState = serde_json::from_value(old).unwrap();
        assert_eq!(world.stats().battle_tactics(0), [0, 0, 0, 0, 0, 1]);
        assert!(world.party_mut().set_in_team(1, true));
        for (role, flags) in initial.into_iter().enumerate() {
            world.stats_mut().set_battle_tactics(role, flags);
        }
        let mut battle = start(&world);
        assert_eq!(
            json!(battle.tactics.map(Tactics::to_battle)),
            sample["incoming"]
        );
        battle.tactics = changed.map(Tactics::from_battle);
        let actor = battle.actor_mut_for_test(0);
        actor.vitals.current.hp = 0;
        actor.vitals.enabled = false;
        let current = BattleCommands::new(battle);
        let session = current.party_session();
        for path in [
            SettlementPath::Victory,
            SettlementPath::Escape,
            SettlementPath::Defeat,
            SettlementPath::Other,
        ] {
            let mut staged = world.clone();
            BattleSettlement::prepare_for(current.battle(), &staged, &data, path, true)
                .unwrap()
                .commit(&mut staged)
                .unwrap();
            let restored: PersistentState =
                serde_json::from_slice(&serde_json::to_vec(&staged).unwrap()).unwrap();
            let flags: [_; 5] = std::array::from_fn(|i| restored.stats().battle_tactics(i));
            let (written, next) = if path == SettlementPath::Other {
                ("initial", "incoming")
            } else {
                ("world", "next")
            };
            assert_eq!(json!(flags), sample[written]);
            let mut commands = BattleCommands::new(start(&restored));
            commands.restore_session(session);
            assert_eq!(
                json!(commands.battle().tactics.map(Tactics::to_battle)),
                sample[next]
            );
        }
    }

    #[test]
    fn victory_needs_both_preliminary_groups_per_enabled_member_and_one_award() {
        let (_, original, _) = fixture();
        for count in 1..=5 {
            let actors = std::array::from_fn(|slot| {
                if slot >= 5 {
                    return original.actor(slot).cloned();
                }
                let mut member = original.actor(0).unwrap().clone();
                member.vitals.enabled = slot < count;
                member.vitals.removed = slot == count - 1;
                Some(member)
            });
            let battle = BattleState::new(actors, Opening::PartyReady, 1, 123);
            assert_eq!(
                BattleSettlement::victory_group_members(&battle),
                std::array::from_fn(|i| i < count)
            );
            assert!(BattleSettlement::victory_reward_available(
                &battle,
                255 - 2 * count
            ));
            assert!(!BattleSettlement::victory_reward_available(
                &battle,
                256 - 2 * count
            ));
            assert!(!BattleSettlement::victory_reward_available(
                &battle,
                usize::MAX
            ));
        }
    }

    #[test]
    fn handbook_uses_hp_and_slot_order_independently_of_payout_or_group_capacity() {
        let (state, original, _) = fixture();
        let data = test_data_with_combat_items(
            &[7395, 7302, 7378].map(|id| RoleDefinition {
                id,
                money: 1,
                reward_item: 42,
                reward_item_count: 1,
                ..Default::default()
            }),
            &[],
            &[],
        );
        let mut actors = std::array::from_fn(|slot| original.actor(slot).cloned());
        for (slot, role, hp) in [(5, 7395, 0), (6, 7302, 0), (7, 7395, 0), (8, 7378, 1)] {
            let mut enemy = original.actor(5).unwrap().clone();
            enemy.role_id = Some(role);
            // Disabled but HP-positive is an injected boundary that isolates
            // the native handbook predicate from the item/money predicate.
            enemy.vitals.current.hp = hp;
            actors[slot] = Some(enemy);
        }
        let battle = BattleState::new(actors, Opening::PartyReady, 1, 500);
        for path in [SettlementPath::Victory, SettlementPath::Escape] {
            for available in [false, true] {
                let plan =
                    BattleSettlement::prepare_for(&battle, &state, &data, path, available).unwrap();
                assert_eq!(plan.report().handbook_roles, [7395, 7302]);
                assert_eq!(plan.report().money_gained, if available { 4 } else { 0 });
                assert_eq!(plan.report().items.len(), if available { 4 } else { 0 });
                let mut saved = state.clone();
                saved.record_encounter([Some(7395), Some(701), None, None, None, None]);
                plan.commit(&mut saved).unwrap();
                let restored: PersistentState =
                    serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
                assert_eq!(
                    restored.encountered_enemies().collect::<Vec<_>>(),
                    [701, 7302, 7395]
                );
            }
        }
        let defeated =
            BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Defeat, true).unwrap();
        assert!(defeated.report().handbook_roles.is_empty());
        let mut saved = state.clone();
        defeated.commit(&mut saved).unwrap();
        assert_eq!(saved.encountered_enemies().count(), 0);
    }

    #[test]
    fn defeat_repairs_a_missing_weapon_without_clamping_world_resources() {
        let (mut state, battle, data) = fixture();
        let saved = Resources {
            hp: 88,
            qi: 18,
            mp: 26,
        };
        state.stats_mut().set_equipment(0, 5, None, &data);
        state.stats_mut().set_battle_resources(0, saved);
        let plan =
            BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Defeat, true).unwrap();
        plan.commit(&mut state).unwrap();
        let role = state.stats().character(0).unwrap();
        assert_eq!(role.equipment()[5], Some(6603));
        assert_eq!(role.current(), saved);
    }

    #[test]
    fn sword_charge_round_trips_only_with_a_written_back_party_member() {
        use crate::openpal3::combat::sword::MagicSwordCharge;
        let (initial, original, data) = fixture();
        for path in [
            SettlementPath::Victory,
            SettlementPath::Escape,
            SettlementPath::Defeat,
        ] {
            for (present, equipped, ko) in [
                (true, true, false),
                (true, true, true),
                (true, false, false),
                (false, false, false),
            ] {
                let mut state = initial.clone();
                state.stats_mut().set_magic_sword_charge(5.75);
                let mut actors = std::array::from_fn(|i| original.actor(i).cloned());
                if ko || !present {
                    state.party_mut().set_in_team(1, true);
                    actors[1] = actors[0].clone();
                }
                if present {
                    let a = actors[0].as_mut().unwrap();
                    a.magic_sword = equipped;
                    a.magic_sword_charge = equipped.then_some(MagicSwordCharge {
                        spell_id: 2224,
                        gain_per_marker: 1,
                        charge: 157.5,
                    });
                    if ko {
                        a.vitals.current.hp = 0;
                        a.vitals.enabled = false;
                    }
                } else {
                    state.party_mut().set_in_team(0, false);
                    actors[0] = None;
                }
                let battle = BattleState::new(actors, Opening::PartyReady, 1, state.money());
                let plan =
                    BattleSettlement::prepare_for(&battle, &state, &data, path, true).unwrap();
                assert_eq!(state.stats().magic_sword_charge(), 5.75);
                plan.commit(&mut state).unwrap();
                let expected = if !present || path == SettlementPath::Defeat {
                    5.75
                } else if equipped {
                    157.5
                } else {
                    0.0
                };
                assert_eq!(state.stats().magic_sword_charge(), expected);
                assert_eq!(state.stats().magic_sword_charge_config(), (2224, 10));
            }
        }
    }

    #[test]
    fn battle_spell_uses_survive_victory_and_escape_but_rank_requires_a_live_reward() {
        let (mut initial, original, _) = fixture();
        let data = test_data_with_combat_items(
            &[RoleDefinition {
                id: 706,
                experience: 3,
                ..Default::default()
            }],
            &[MagicDefinition {
                id: 301,
                kind: 2,
                elements: [false, false, true, false, false],
                usable_by: [true, false, false, false, false],
                proficiency_uses: [15, 30, 45],
                ..Default::default()
            }],
            &[],
        );
        for _ in 0..14 {
            initial.magic_mut().record_cast(0, 301);
        }
        for path in [
            SettlementPath::Victory,
            SettlementPath::Escape,
            SettlementPath::Defeat,
        ] {
            for (ko, group) in [(false, true), (true, true), (false, false)] {
                let mut state = initial.clone();
                let mut actors = std::array::from_fn(|slot| original.actor(slot).cloned());
                if ko {
                    state.party_mut().set_in_team(1, true);
                    actors[1] = actors[0].clone();
                    let caster = actors[0].as_mut().unwrap();
                    caster.vitals.enabled = false;
                    caster.vitals.current.hp = 0;
                }
                let mut battle = BattleState::new(actors, Opening::PartyReady, 1, state.money());
                battle.set_party_magic(state.magic().clone());
                battle.record_party_cast(0, 301);
                let plan =
                    BattleSettlement::prepare_for(&battle, &state, &data, path, group).unwrap();
                assert_eq!(state.magic().progress(0, 301).unwrap().uses, 14);
                let report = plan.commit(&mut state).unwrap();
                let copied = path != SettlementPath::Defeat;
                let promoted = copied && group && !ko;
                let progress = state.magic().progress(0, 301).unwrap();
                assert_eq!(progress.uses, if copied { 15 } else { 14 });
                assert_eq!(progress.level, u8::from(promoted));
                assert_eq!(
                    report.gains.contains(&Gain::SpellLevel {
                        role: 0,
                        spell: 301,
                        level: 2
                    }),
                    promoted
                );
                if copied && group {
                    assert_eq!(report.result_cards[0].unwrap().spell_uses[3], 15);
                }
            }
        }
    }

    #[test]
    fn result_four_repairs_only_participant_hp_without_triggering_escape_rewards() {
        let (mut state, original, data) = fixture();
        state.party_mut().set_in_team(1, true);
        for role in 0..3 {
            state.stats_mut().set_battle_resources(
                role,
                Resources {
                    hp: 88,
                    qi: 18,
                    mp: 26,
                },
            );
        }
        state.set_battle_favor(1, 50);
        let mut actors = std::array::from_fn(|slot| original.actor(slot).cloned());
        let mut fallen = actors[0].clone().unwrap();
        fallen.vitals.enabled = false;
        fallen.vitals.current.hp = 0;
        fallen.level = state.stats().character(1).unwrap().level();
        actors[1] = Some(fallen);
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 500);
        battle.set_party_magic(state.magic().clone());
        battle.record_party_cast(0, 301);
        battle.protection_favor[1] = 1;
        let before = state.battle_fields();
        for group in [true, false] {
            let mut saved = state.clone();
            let plan =
                BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Other, group)
                    .unwrap();
            let duplicate =
                BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Other, group)
                    .unwrap();
            let report = plan.commit(&mut saved).unwrap();
            assert_eq!(
                duplicate.commit(&mut saved),
                Err(SettlementFailure::StaleWorld)
            );
            for (role, hp) in [(0, 10), (1, 1), (2, 88)] {
                assert_eq!(
                    saved.stats().character(role).unwrap().current(),
                    Resources { hp, qi: 18, mp: 26 }
                );
            }
            assert_eq!(saved.money(), before.money);
            assert_eq!(saved.magic(), &before.magic);
            assert_eq!(saved.battle_fields().favor, before.favor);
            assert_eq!(saved.inventory(), &before.inventory);
            assert_eq!(saved.encountered_enemies().count(), 0);
            assert!(report.items.is_empty() && report.gains.is_empty());
            assert!(report.result_cards.iter().all(Option::is_none));
            assert_eq!(report.pending_experience, [0; 5]);
        }
    }

    #[test]
    fn battle_reward_appends_directly_without_the_script_pearls_link() {
        let (mut state, original, data) = fixture();
        assert!(state.add_item(42, 98, &data));
        let mut actors = std::array::from_fn(|slot| original.actor(slot).cloned());
        actors[5].as_mut().unwrap().extra_drop = 6119;
        actors[6] = actors[5].clone();
        let battle = BattleState::new(actors, Opening::PartyReady, 1, 123);
        let plan = BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true)
            .unwrap();
        let report = plan.commit(&mut state).unwrap();
        assert_eq!(report.items, [(42, 2), (6119, 1), (42, 2), (6119, 1)]);
        assert_eq!(state.inventory().quantity(42), 99);
        assert_eq!(state.inventory().quantity(6119), 2);
        assert!(!state.inventory().contains(8146));
        assert_eq!(report.handbook_roles, [706]);
    }

    #[test]
    fn attack_914_loss_survives_all_exits_without_replay_or_linked_item_removal() {
        use super::super::loot::StackLoss;
        for path in [SettlementPath::Victory, SettlementPath::Escape, SettlementPath::Defeat] {
            let (mut state, battle, data) = fixture();
            assert!(state.add_item(6119, 7, &data));
            assert!(state.add_item(42, 8, &data));
            let loss = StackLoss { index: 0, id: 6119, count: 7 };
            assert!(!state.lose_battle_stack(StackLoss { count: 6, ..loss }));
            assert!(!state.lose_battle_stack(StackLoss { index: 1, ..loss }));
            assert!(state.lose_battle_stack(loss));
            assert!(!state.lose_battle_stack(loss));
            let plan = BattleSettlement::prepare_for(&battle, &state, &data, path, true).unwrap();
            let report = plan.commit(&mut state).unwrap();
            assert!(!state.inventory().contains(6119));
            assert_eq!(state.inventory().quantity(8146), 1);
            let drop: i32 = report.items.iter().filter(|(id, _)| *id == 42).map(|(_, n)| n).sum();
            assert_eq!(state.inventory().quantity(42), 8 + drop);
        }
    }

    #[test]
    fn battle_formation_commits_ko_slots_atomically_and_preserves_absent_members() {
        use SettlementPath::{Defeat, Escape, Other, Victory};
        let (mut source, original, data) = fixture();
        source.party_mut().set_in_team(1, true);
        let mut actors = std::array::from_fn(|slot| original.actor(slot).cloned());
        let mut fallen = actors[0].clone().unwrap();
        fallen.vitals.enabled = false;
        fallen.vitals.current.hp = 0;
        fallen.level = source.stats().character(1).unwrap().level();
        actors[1] = Some(fallen);
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 123);
        let positions = std::array::from_fn(|slot| [1, 6, 5].get(slot).copied());
        battle.set_formation(positions, [AttackPattern::Single; ACTOR_SLOTS]);
        for path in [Victory, Defeat, Escape, Other] {
            let mut state = source.clone();
            let plan = BattleSettlement::prepare_for(&battle, &state, &data, path, false).unwrap();
            state.party_mut().set_in_team(2, true);
            state.party_mut().place_member(2, 4);
            state.party_mut().set_in_team(2, false);
            plan.commit(&mut state).unwrap();
            let expected = if path == Other { [3, 1, 4] } else { [1, 6, 4] };
            assert_eq!(
                [0, 1, 2].map(|role| state.party().formation_slot(role).unwrap()),
                expected
            );
        }
        for conflict in 0..4 {
            let mut state = source.clone();
            let plan =
                BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true)
                    .unwrap();
            match conflict {
                0 => assert!(state.party_mut().place_member(0, 2)),
                1 => assert!(state.party_mut().set_in_team(1, false)),
                2 => assert!(state.party_mut().set_in_team(2, true)),
                _ => state.add_money(1),
            }
            let concurrent = serde_json::to_value(&state).unwrap();
            assert_eq!(plan.commit(&mut state), Err(SettlementFailure::StaleWorld));
            assert_eq!(serde_json::to_value(&state).unwrap(), concurrent);
        }
        battle.set_formation([Some(7); ACTOR_SLOTS], [AttackPattern::Single; ACTOR_SLOTS]);
        assert!(matches!(
            BattleSettlement::prepare(&battle, &source, &data, BattleOutcome::Defeat, true),
            Err(SettlementFailure::InvalidParameters)
        ));
    }

    #[test]
    fn prepared_settlement_is_atomic_and_rejects_stale_world_without_partial_rewards() {
        let (mut state, battle, data) = fixture();
        let before = state.battle_fields();
        let plan = BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true)
            .unwrap();
        assert_eq!(state.battle_fields(), before);
        assert_eq!(plan.report().pending_experience[0], 130);
        state.add_money(1);
        let changed = state.battle_fields();
        assert_eq!(plan.commit(&mut state), Err(SettlementFailure::StaleWorld));
        assert_eq!(state.battle_fields(), changed);
        assert_eq!(state.encountered_enemies().count(), 0);
    }

    #[test]
    fn protection_favor_caps_before_victory_ko_repair_and_commits_once() {
        use SettlementPath::{Defeat, Escape, Victory};
        for (path, hp, initial, contacts, expected) in [
            (Victory, 4, 5, 3, 8),
            (Victory, 4, 999, 1, 999),
            (Victory, 0, 998, 3, 997),
            (Victory, 0, 0, 1, 0),
            (Victory, 0, 5, 3, 6),
            (Escape, 4, 5, 3, 8),
            (Escape, 0, 5, 3, 8),
            (Escape, 0, 998, 3, 999),
            (Defeat, 0, 5, 3, 5),
        ] {
            let (mut state, original, data) = fixture();
            state.party_mut().set_in_team(1, true);
            state.set_battle_favor(1, initial);
            let mut actors = std::array::from_fn(|slot| original.actor(slot).cloned());
            let mut ally = PhysicalActor::new(
                state.stats().character(1).unwrap().level(),
                state.stats().attributes(1, &data).unwrap(),
                Resources { hp, qi: 2, mp: 3 },
            );
            ally.vitals.enabled = hp > 0;
            actors[1] = Some(ally);
            let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 123);
            battle.protection_favor[1] = contacts;
            let before = state.battle_fields();
            let plan = BattleSettlement::prepare_for(&battle, &state, &data, path, true).unwrap();
            let replay = BattleSettlement::prepare_for(&battle, &state, &data, path, true).unwrap();
            assert_eq!(state.battle_fields(), before);
            plan.commit(&mut state).unwrap();
            let mut favor = before.favor;
            favor[1] = expected;
            assert_eq!(state.battle_fields().favor, favor);
            let saved = state.battle_fields();
            assert_eq!(
                replay.commit(&mut state),
                Err(SettlementFailure::StaleWorld)
            );
            assert_eq!(state.battle_fields(), saved);
        }
    }

    #[test]
    fn partial_escape_pays_once_without_the_kill_bonus_or_victory_ko_repair() {
        let (mut state, battle, data) = fixture();
        state.party_mut().set_in_team(1, true);
        let mut actors = std::array::from_fn(|slot| battle.actor(slot).cloned());
        let mut ko = PhysicalActor::new(
            state.stats().character(1).unwrap().level(),
            state.stats().attributes(1, &data).unwrap(),
            Resources {
                hp: 0,
                qi: 2,
                mp: 3,
            },
        );
        ko.vitals.enabled = false;
        actors[1] = Some(ko);
        let mut survivor = actors[5].clone().unwrap();
        survivor.vitals.enabled = true;
        survivor.vitals.current.hp = 50;
        survivor.death_credit = None;
        actors[6] = Some(survivor);
        let battle = BattleState::new(actors, Opening::PartyReady, 1, 123);
        let before = state.battle_fields();
        let plan = BattleSettlement::prepare_escape(&battle, &state, &data, true).unwrap();
        assert_eq!(state.battle_fields(), before);
        assert_eq!(plan.report().pending_experience, [100, 0, 0, 0, 0]);
        assert_eq!(plan.report().items, [(42, 2)]);
        let mut lifecycle = StoryBattleLifecycle::default();
        let id = lifecycle
            .request_encounter(7, [706, 706, 0, 0, 0, 0], true, Opening::Normal)
            .unwrap();
        lifecycle.begin(id).unwrap();
        lifecycle
            .escape_encounter(id, || plan.commit(&mut state).map(|_| ()))
            .unwrap();
        assert!(
            lifecycle
                .escape_encounter(id, || -> Result<(), ()> { unreachable!() })
                .is_err()
        );
        assert_eq!(state.money(), 133);
        assert_eq!(state.inventory().quantity(42), 2);
        assert_eq!(state.stats().character(0).unwrap().experience(), 100);
        assert_eq!(state.stats().character(1).unwrap().current().hp, 0);
        assert_eq!(state.battle_fields().favor, before.favor);
        // 0x405a20 publishes result 2 for ordinary escape.
        assert_eq!(lifecycle.script_result(), Some(true));
        assert_eq!(
            lifecycle.take_return(id),
            Ok(Some(BattleReturn::ContinueStory {
                restore_input: true,
            }))
        );
    }

    #[test]
    fn fled_enemies_contribute_no_money_experience_or_drops_to_victory() {
        let (state, fixture, data) = fixture();
        let mut actors = std::array::from_fn(|slot| fixture.actor(slot).cloned());
        let enemy = actors[5].as_mut().unwrap();
        enemy.vitals.enabled = true;
        enemy.vitals.current.hp = 50;
        enemy.death_credit = None;
        enemy.turn_escape_chance = 100.;
        let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 123);
        assert!(battle.try_enemy_escape(5));
        let plan = BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true)
            .unwrap();
        assert_eq!(plan.report().pending_experience, [0; 5]);
        assert_eq!(plan.report().money_gained, 0);
        assert!(plan.report().items.is_empty());
    }

    #[test]
    fn story_commit_awards_and_refills_once_without_replacing_unrelated_world_state() {
        let (mut state, battle, data) = fixture();
        let mut lifecycle = StoryBattleLifecycle::default();
        let id = lifecycle.request([706, 0, 0, 0, 0, 0], false).unwrap();
        lifecycle.begin(id).unwrap();
        lifecycle
            .finish_presentation(id, BattleOutcome::Victory)
            .unwrap();
        let first = BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true)
            .unwrap();
        let duplicate =
            BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true)
                .unwrap();
        state.advance_play_time(5.0);
        let action = lifecycle
            .settle(id, || first.commit(&mut state).map(|_| ()))
            .unwrap();
        assert_eq!(
            action,
            BattleReturn::ContinueStory {
                restore_input: false
            }
        );
        assert_eq!(state.stats().character(0).unwrap().experience(), 130);
        assert_eq!(state.stats().character(0).unwrap().current().hp, 96);
        assert_eq!(state.money(), 133);
        assert_eq!(state.inventory().quantity(42), 2);
        assert_eq!(state.play_seconds(), 5);
        let restored: PersistentState =
            serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
        assert_eq!(restored.battle_fields(), state.battle_fields());
        assert!(
            lifecycle
                .settle(id, || duplicate.commit(&mut state).map(|_| ()))
                .is_err()
        );
        assert_eq!(state.stats().character(0).unwrap().experience(), 130);
        assert_eq!(state.inventory().quantity(42), 2);
    }

    #[test]
    fn result_cards_reflect_ko_repair_without_granting_experience_or_reviving_the_actor() {
        let (mut state, battle, _) = fixture();
        let data = test_data_with_combat_items(
            &[RoleDefinition {
                id: 706,
                experience: 100,
                money: 10,
                reward_item: 42,
                reward_item_count: 2,
                ..Default::default()
            }],
            &[MagicDefinition {
                id: 301,
                kind: 2,
                elements: [false, false, true, false, false],
                usable_by: [true, false, false, false, false],
                proficiency_uses: [15, 30, 45],
                ..Default::default()
            }],
            &[ItemDefinition {
                id: 6603,
                category: 11,
                ..Default::default()
            }],
        );
        let mut value = serde_json::to_value(&state).unwrap();
        value["magic"]["learned"][0]["301"]["uses"] = serde_json::json!(15);
        state = serde_json::from_value(value).unwrap();
        state.party_mut().set_in_team(1, true);
        let mut actors = std::array::from_fn(|role| battle.actor(role).cloned());
        actors[0].as_mut().unwrap().poison.active[3] = true;
        let maximum = state.stats().attributes(1, &data).unwrap();
        let mut defeated = PhysicalActor::new(
            state.stats().character(1).unwrap().level(),
            maximum,
            Resources {
                hp: 0,
                qi: 2,
                mp: 3,
            },
        );
        defeated.vitals.enabled = false;
        actors[1] = Some(defeated);
        let battle = BattleState::new(actors, Opening::PartyReady, 1, battle.money());
        let original = state.clone();
        let before = state.battle_fields();
        let plan = BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true)
            .unwrap();
        assert_eq!(state.battle_fields(), before);
        assert_eq!(
            plan.report().gains,
            [
                Gain::Level { role: 0, level: 2 },
                Gain::SpellLevel {
                    role: 0,
                    spell: 301,
                    level: 2
                },
            ]
        );
        let live = plan.report().result_cards[0].unwrap();
        assert_eq!(live.current, live.maximum);
        assert_eq!(live.current.hp, 96);
        assert_eq!(live.conditions, [false, false, false, true, false]);
        assert_eq!(live.spell_uses, [0, 0, 0, 15, 0, 0]);
        let ko = plan.report().result_cards[1].unwrap();
        assert_eq!(ko.current.hp, 1);
        assert_eq!(ko.earned_experience, 0);
        let report = plan.commit(&mut state).unwrap();
        assert_eq!(report.result_cards[1].unwrap(), ko);
        assert_eq!(state.stats().character(1).unwrap().current().hp, 1);
        assert_eq!(battle.actor(1).unwrap().vitals.current.hp, 0);
        for (outcome, available) in [
            (BattleOutcome::Victory, false),
            (BattleOutcome::Defeat, true),
        ] {
            let plan =
                BattleSettlement::prepare(&battle, &original, &data, outcome, available).unwrap();
            assert!(plan.report().gains.is_empty());
            assert!(plan.report().result_cards.iter().all(Option::is_none));
        }
    }

    #[test]
    fn missing_reward_data_never_mutates_stats_or_inventory() {
        let (state, battle, _) = fixture();
        let data = test_data_with_combat_items(
            &[RoleDefinition {
                id: 706,
                experience: 100,
                money: 10,
                reward_item: 987654,
                reward_item_count: 1,
                ..Default::default()
            }],
            &[],
            &[ItemDefinition {
                id: 6603,
                category: 11,
                ..Default::default()
            }],
        );
        let before = state.battle_fields();
        assert!(matches!(
            BattleSettlement::prepare(&battle, &state, &data, BattleOutcome::Victory, true),
            Err(SettlementFailure::UnknownItem)
        ));
        assert_eq!(state.battle_fields(), before);
    }

    pub(super) fn load_settlement_data() -> StatsData {
        use common::store_ext::StoreExt2;
        let vfs = packfs::init_virtual_fs(
            std::env::var("PAL3_ASSET_PATH").expect("PAL3_ASSET_PATH"),
            None,
        );
        let database = vfs
            .read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
            .unwrap();
        let combat = vfs
            .read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
            .unwrap();
        StatsData::load(&database, &combat).unwrap()
    }

    #[test]
    #[ignore = "requires original assets and PAL3_SETTLEMENT_TRACE"]
    fn native_settlement_and_corpse_gates_match_pc_trace() {
        use super::super::{CombatRng, loot::CorpseDrop};
        use serde::Deserialize;

        #[derive(Deserialize)]
        struct Trace {
            settlements: Vec<Case>,
            corpses: Vec<Gate>,
        }
        #[derive(Deserialize)]
        struct Gate {
            case: String,
            role: u32,
            item: u32,
            required: u32,
            chance: i16,
            spell: u32,
            hp: i32,
            center: bool,
            before: u32,
            seed: u32,
            after: u32,
            draws: u32,
            end: u32,
        }
        #[derive(Deserialize)]
        struct Actor {
            current: [i32; 3],
            enabled: bool,
            bonus: [f32; 3],
        }
        #[derive(Deserialize)]
        struct Enemy {
            id: u32,
            hp: i32,
            enabled: bool,
            removed: bool,
            source: i32,
            time: f32,
            extra: u32,
        }
        #[derive(Deserialize)]
        struct Case {
            case: String,
            actors: Vec<Option<Actor>>,
            enemies: [Enemy; 6],
            phase: u8,
            ending: u8,
            full: bool,
            spell: u32,
            uses: u8,
            spell_state: [[u8; 2]; 2],
            players: Vec<[i32; 9]>,
            money: i32,
            items: Vec<(u32, i32)>,
            known: Vec<u32>,
        }

        let data = load_settlement_data();
        let path = std::env::var("PAL3_SETTLEMENT_TRACE").expect("PAL3_SETTLEMENT_TRACE");
        let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!((trace.settlements.len(), trace.corpses.len()), (55, 253));
        for gate in trace.corpses {
            let definition = data.combat_role(gate.role).unwrap();
            let recipe = CorpseDrop {
                item: definition.corpse_item,
                spell: definition.corpse_spell,
                chance: definition.corpse_chance,
            };
            assert_eq!(
                (recipe.item, recipe.spell, recipe.chance),
                (gate.item, gate.required, gate.chance)
            );
            let mut rng = CombatRng::new(gate.seed);
            let item = recipe
                .roll(gate.spell, gate.hp, gate.center, &mut rng)
                .unwrap_or(gate.before);
            assert_eq!(
                (item, rng.draws(), rng.state()),
                (gate.after, gate.draws, gate.end),
                "role {} {}",
                gate.role,
                gate.case
            );
        }
        for case in trace.settlements {
            let mut value = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
            value["money"] = 660.into();
            for role in 0..5 {
                value["party"]["members"][role] =
                    case.actors.get(role).is_some_and(Option::is_some).into();
                value["favor"][role] = 5.into();
                let stats = &mut value["stats"]["characters"][role];
                stats["level"] = 1.into();
                stats["experience"] = 0.into();
                stats["current"] = serde_json::to_value(Resources {
                    hp: 88,
                    qi: 18,
                    mp: 26,
                })
                .unwrap();
            }
            let mut state: PersistentState = serde_json::from_value(value).unwrap();
            if case.spell != 0 {
                assert!(state.magic_mut().learn(0, case.spell, &data));
                for _ in 0..case.uses {
                    state.magic_mut().record_cast(0, case.spell);
                }
            }
            let mut actors = std::array::from_fn(|_| None);
            for (role, input) in case.actors.iter().enumerate() {
                let Some(player) = input else { continue };
                let [hp, qi, mp] = player.current;
                let mut actor = PhysicalActor::new(
                    1,
                    Attributes {
                        hp: 120,
                        qi: 25,
                        mp: 40,
                        ..Default::default()
                    },
                    Resources { hp, qi, mp },
                );
                actor.vitals.enabled = player.enabled;
                actor.experience_bonus_percent = player.bonus[0];
                actor.money_bonus_percent = player.bonus[1];
                actors[role] = Some(actor);
            }
            for (slot, enemy) in case.enemies.iter().enumerate() {
                if enemy.id == 0 {
                    continue;
                }
                let role = data.combat_role(enemy.id).unwrap();
                let mut actor = PhysicalActor::new(
                    role.level,
                    Attributes {
                        hp: enemy.hp.max(1),
                        ..Default::default()
                    },
                    Resources {
                        hp: enemy.hp,
                        qi: 0,
                        mp: 0,
                    },
                );
                actor.role_id = Some(enemy.id);
                actor.vitals.enabled = enemy.enabled;
                actor.vitals.removed = enemy.removed;
                actor.death_credit = Some(DeathCredit {
                    source: enemy.source,
                    time: enemy.time,
                });
                actor.extra_drop = enemy.extra;
                actors[slot + 5] = Some(actor);
            }

            let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 500);
            battle.set_party_magic(state.magic().clone());
            if case.spell != 0 {
                battle.record_party_cast(0, case.spell);
            }
            let path = match (case.phase, case.ending) {
                (2, 5) => SettlementPath::Victory,
                (2, 7) => SettlementPath::Defeat,
                (4, 5) => SettlementPath::Escape,
                _ => panic!("Unexpected outcome for {}", case.case),
            };
            let plan =
                BattleSettlement::prepare_for(&battle, &state, &data, path, !case.full).unwrap();
            let report = plan.commit(&mut state).unwrap();
            assert_eq!(state.money(), case.money, "{}", case.case);
            assert_eq!(report.items, case.items, "{}", case.case);
            assert_eq!(report.handbook_roles, case.known, "{}", case.case);
            let mut expected = case.players.iter();
            for (role, player) in case.actors.iter().enumerate() {
                if player.is_none() {
                    continue;
                }
                let stats = state.stats().character(role as i32).unwrap();
                let Resources { hp, qi, mp } = stats.current();
                let actual = [
                    report.pending_experience[role],
                    stats.experience(),
                    stats.level(),
                    hp,
                    qi,
                    mp,
                    state.battle_fields().favor[role],
                ];
                assert_eq!(
                    actual,
                    expected.next().unwrap()[..7],
                    "{} role {role}",
                    case.case
                );
            }
            assert!(expected.next().is_none());
            if case.spell != 0 {
                let spell = state.magic().progress(0, case.spell).unwrap();
                assert_eq!(
                    [spell.uses, spell.level],
                    case.spell_state[0],
                    "{}",
                    case.case
                );
            }
        }
    }

    #[test]
    #[ignore = "requires original assets and PAL3_STORAGE_TRACE"]
    fn original_settlement_bag_book_and_ko_writeback_match_pc() {
        use serde::Deserialize;
        use std::collections::BTreeSet;

        #[derive(Deserialize)]
        struct Trace {
            rewards: Vec<Reward>,
        }

        #[derive(Deserialize)]
        struct Reward {
            case: String,
            roles: Vec<u32>,
            dead: Vec<usize>,
            freed: Vec<usize>,
            extras: Vec<u32>,
            forced_hp: Option<i32>,
            party: Vec<i32>,
            favor: i32,
            contacts: i32,
            phase: u8,
            results: [u8; 2],
            full: bool,
            initial: Vec<(u32, i32)>,
            seen: Vec<u32>,
            grants: Vec<(u32, i32)>,
            bag: Vec<(u32, i32)>,
            known: Vec<u32>,
            players: Vec<[i32; 9]>,
            events: Vec<serde_json::Value>,
        }

        let data = load_settlement_data();
        let path = std::env::var("PAL3_STORAGE_TRACE").expect("PAL3_STORAGE_TRACE");
        let trace: Trace = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(trace.rewards.len(), 86);
        for row in trace.rewards {
            let label = format!(
                "{} {:?} phase {} full {}",
                row.case, row.roles, row.phase, row.full
            );
            let mut value = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
            value["money"] = 660.into();
            for role in 0..5 {
                value["party"]["members"][role] = (role < row.party.len()).into();
                value["favor"][role] = (if role == 1 { row.favor } else { 5 }).into();
                let stats = &mut value["stats"]["characters"][role];
                stats["level"] = 1.into();
                stats["experience"] = 0.into();
                stats["current"] = serde_json::to_value(Resources {
                    hp: 88,
                    qi: 18,
                    mp: 26,
                })
                .unwrap();
            }
            let mut state: PersistentState = serde_json::from_value(value).unwrap();
            state.record_encounter(std::array::from_fn(|n| row.seen.get(n).copied()));
            for &(item, count) in &row.initial {
                assert!(state.add_item(item as i32, count, &data));
            }
            let mut actors = std::array::from_fn(|_| None);
            for (slot, &hp) in row.party.iter().enumerate() {
                let mut actor = PhysicalActor::new(
                    1,
                    Attributes {
                        hp: 120,
                        qi: 25,
                        mp: 40,
                        ..Default::default()
                    },
                    Resources { hp, qi: 4, mp: 5 },
                );
                actor.vitals.enabled = hp > 0;
                actors[slot] = Some(actor);
            }
            for (index, &role) in row.roles.iter().enumerate() {
                let definition = data.combat_role(role).unwrap();
                let mut hp = if row.dead.contains(&index) { 0 } else { 10 };
                if index == 0 {
                    hp = row.forced_hp.unwrap_or(hp);
                }
                let mut actor = PhysicalActor::new(
                    definition.level,
                    Attributes {
                        hp: hp.max(1),
                        ..Default::default()
                    },
                    Resources { hp, qi: 0, mp: 0 },
                );
                actor.role_id = Some(role);
                actor.vitals.enabled = !row.dead.contains(&index);
                actor.vitals.removed = row.freed.contains(&index);
                if !actor.vitals.enabled {
                    actor.death_credit = Some(DeathCredit {
                        source: 0,
                        time: 1.0,
                    });
                }
                actor.extra_drop = row.extras.get(index).copied().unwrap_or_default();
                actors[index + 5] = Some(actor);
            }
            let mut battle = BattleState::new(actors, Opening::PartyReady, 1, 500);
            battle.protection_favor[1] = row.contacts;
            let path = match (row.phase, row.results[0]) {
                (2, 5) => SettlementPath::Victory,
                (2, 7) => SettlementPath::Defeat,
                (4, 5) => SettlementPath::Escape,
                _ => panic!("{label}"),
            };
            let plan =
                BattleSettlement::prepare_for(&battle, &state, &data, path, !row.full).unwrap();
            let report = plan.commit(&mut state).unwrap();
            assert_eq!(report.items, row.grants, "{label}");
            let bag: Vec<_> = state
                .inventory()
                .stacks()
                .iter()
                .map(|s| (s.id, s.count))
                .collect();
            assert_eq!(bag, row.bag, "{label}");
            let mut order = Vec::new();
            for event in row.events.iter().filter(|e| e[1] == "role") {
                let role = event[2].as_u64().unwrap() as u32;
                if !order.contains(&role) {
                    order.push(role);
                }
            }
            assert_eq!(report.handbook_roles, order, "{label}");
            let known = row.known.into_iter().collect::<BTreeSet<_>>();
            assert_eq!(
                state.encountered_enemies().collect::<BTreeSet<_>>(),
                known,
                "{label}"
            );
            for (role, expected) in row.players.iter().enumerate() {
                let saved = state.stats().character(role as i32).unwrap();
                let Resources { hp, qi, mp } = saved.current();
                assert_eq!(
                    [hp, qi, mp, state.battle_fields().favor[role]],
                    expected[3..7],
                    "{label}"
                );
                if let Some(card) = &report.result_cards[role] {
                    assert_eq!(card.current.hp, expected[8], "{label}");
                }
            }
        }
    }

    #[test]
    #[ignore = "requires original assets and PAL3_SETTLEMENT_ORACLE"]
    fn original_resource_experience_level_money_and_drop_settlement_match() {
        let data = load_settlement_data();
        let fixtures: serde_json::Value = serde_json::from_slice(
            &std::fs::read(
                std::env::var("PAL3_SETTLEMENT_ORACLE").expect("PAL3_SETTLEMENT_ORACLE"),
            )
            .unwrap(),
        )
        .unwrap();
        for (case_index, case) in fixtures["cases"]
            .as_array()
            .or_else(|| fixtures["settlement"].as_array())
            .unwrap()
            .iter()
            .enumerate()
        {
            let mut value = serde_json::to_value(PersistentState::new("OpenPAL3".into())).unwrap();
            value["money"] = case["money"].clone();
            value["favor"] = case["favor"].clone();
            for role in 0..5 {
                let before = &case["before"][role];
                value["party"]["members"][role] =
                    serde_json::json!(case["members"].as_u64().unwrap() & (1 << role) != 0);
                let character = &mut value["stats"]["characters"][role];
                character["level"] = before["level"].clone();
                character["experience"] = before["experience"].clone();
                character["base"] = serde_json::to_value(attributes(&before["base"])).unwrap();
                character["current"] = serde_json::to_value(resources(&before["current"])).unwrap();
                character["equipment"][5] = before["weapon"].clone();
            }
            let mut state: PersistentState = serde_json::from_value(value).unwrap();
            let mut actors = std::array::from_fn(|_| None);
            for role in 0..5 {
                let input = &case["party"][role];
                if input.is_null() {
                    continue;
                }
                let mut actor = PhysicalActor::new(
                    state.stats().character(role as i32).unwrap().level(),
                    state.stats().attributes(role as i32, &data).unwrap(),
                    resources(&input["current"]),
                );
                actor.vitals.maximum = resources(&input["maximum"]);
                actor.vitals.enabled = input["enabled"].as_bool().unwrap();
                actor.vitals.removed = input["removed"].as_bool().unwrap();
                actor.experience_bonus_percent = input["exp_bonus"].as_f64().unwrap() as f32;
                actor.money_bonus_percent = input["money_bonus"].as_f64().unwrap() as f32;
                actors[role] = Some(actor);
            }
            for (index, input) in case["enemies"].as_array().unwrap().iter().enumerate() {
                let id = input["role_id"].as_u64().unwrap() as u32;
                let definition = data.combat_role(id).unwrap();
                let mut actor = PhysicalActor::new(
                    definition.level,
                    Attributes {
                        hp: 100,
                        ..Default::default()
                    },
                    Resources {
                        hp: input["hp"].as_i64().unwrap() as i32,
                        qi: 0,
                        mp: 0,
                    },
                );
                actor.role_id = Some(id);
                actor.vitals.enabled = input["enabled"].as_bool().unwrap();
                actor.extra_drop = input["extra_drop"].as_u64().unwrap_or(0) as u32;
                if !actor.vitals.enabled {
                    actor.death_credit = Some(DeathCredit {
                        source: input["killer"].as_i64().unwrap() as i32,
                        time: input["death_time"].as_f64().unwrap() as f32,
                    });
                }
                actors[index + 5] = Some(actor);
            }
            let battle = BattleState::new(
                actors,
                Opening::PartyReady,
                1,
                case["battle_money"].as_i64().unwrap() as i32,
            );
            let outcome = if case["outcome"] == 2 {
                BattleOutcome::Victory
            } else {
                BattleOutcome::Defeat
            };
            let plan = BattleSettlement::prepare(
                &battle,
                &state,
                &data,
                outcome,
                case["reward_group"].as_bool().unwrap(),
            )
            .unwrap();
            for role in 0..5 {
                assert_eq!(
                    i64::from(plan.report().pending_experience[role]),
                    case["pending"][role].as_i64().unwrap(),
                    "case {case_index}"
                );
            }
            let grants: Vec<(u32, i32)> = case["grants"]
                .as_array()
                .unwrap()
                .iter()
                .map(|grant| {
                    (
                        grant[0].as_u64().unwrap() as u32,
                        grant[1].as_i64().unwrap() as i32,
                    )
                })
                .collect();
            assert_eq!(plan.report().items, grants, "case {case_index}");
            if let Some(gains) = case.get("gains") {
                let actual: Vec<_> = plan
                    .report()
                    .gains
                    .iter()
                    .map(|gain| match *gain {
                        Gain::Level { role, level } => serde_json::json!(["level", role, level]),
                        Gain::LearnedSpell { role, spell } => {
                            serde_json::json!(["learned", role, spell])
                        }
                        Gain::SpellLevel { role, spell, level } => {
                            serde_json::json!(["rank", role, spell, level])
                        }
                    })
                    .collect();
                assert_eq!(serde_json::json!(actual), *gains, "case {case_index}");
                if let Some(cards) = case["cards"]
                    .as_array()
                    .filter(|_| case["reward_group"] == true && outcome == BattleOutcome::Victory)
                {
                    for role in 0..5 {
                        let snapshot = plan.report().result_cards[role];
                        let native = &cards[role];
                        if native.is_null() {
                            assert!(snapshot.is_none());
                            continue;
                        }
                        let snapshot = snapshot.unwrap();
                        assert_eq!(snapshot.level, native["level"].as_i64().unwrap() as i32);
                        assert_eq!(
                            snapshot.earned_experience,
                            native["earned_experience"].as_i64().unwrap() as i32
                        );
                        assert_eq!(
                            snapshot.current,
                            // The legacy "cards" capture precedes KO repair.
                            resources(&case["after"][role]["current"]),
                            "case {case_index} role {role}"
                        );
                        assert_eq!(
                            snapshot.maximum,
                            resources(&native["maximum"]),
                            "case {case_index} role {role}"
                        );
                        assert_eq!(serde_json::json!(snapshot.spell_uses), native["spell_uses"]);
                        assert_eq!(serde_json::json!(snapshot.conditions), native["conditions"]);
                    }
                } else {
                    assert!(plan.report().result_cards.iter().all(Option::is_none));
                }
            }
            plan.commit(&mut state).unwrap();
            for role in 0..5 {
                let actual = state.stats().character(role as i32).unwrap();
                let expected = &case["after"][role];
                assert_eq!(
                    i64::from(actual.level()),
                    expected["level"].as_i64().unwrap(),
                    "case {case_index} role {role}"
                );
                assert_eq!(
                    i64::from(actual.experience()),
                    expected["experience"].as_i64().unwrap(),
                    "case {case_index} role {role}"
                );
                assert_eq!(
                    actual.base(),
                    attributes(&expected["base"]),
                    "case {case_index} role {role}"
                );
                assert_eq!(
                    actual.current(),
                    resources(&expected["current"]),
                    "case {case_index} role {role}"
                );
                let learned: Vec<u32> = data
                    .magics()
                    .filter(|definition| {
                        state.magic().progress(role as i32, definition.id).is_some()
                    })
                    .map(|definition| definition.id)
                    .collect();
                let expected_learned: Vec<u32> = expected["learned"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| id.as_u64().unwrap() as u32)
                    .collect();
                assert_eq!(learned, expected_learned, "case {case_index} role {role}");
            }
            assert_eq!(
                i64::from(state.money()),
                case["after_money"].as_i64().unwrap(),
                "case {case_index}"
            );
            let snapshot = state.battle_fields();
            for role in 0..5 {
                assert_eq!(
                    i64::from(snapshot.favor[role]),
                    case["after_favor"][role].as_i64().unwrap(),
                    "case {case_index}"
                );
            }
        }
    }

    fn resources(value: &serde_json::Value) -> Resources {
        Resources {
            hp: value[0].as_i64().unwrap() as i32,
            qi: value[1].as_i64().unwrap() as i32,
            mp: value[2].as_i64().unwrap() as i32,
        }
    }

    fn attributes(value: &serde_json::Value) -> Attributes {
        Attributes {
            hp: value[0].as_i64().unwrap() as i32,
            qi: value[1].as_i64().unwrap() as i32,
            mp: value[2].as_i64().unwrap() as i32,
            attack: value[3].as_i64().unwrap() as i32,
            defense: value[4].as_i64().unwrap() as i32,
            speed: value[5].as_i64().unwrap() as i32,
            luck: value[6].as_i64().unwrap() as i32,
            elements: std::array::from_fn(|i| value[7 + i].as_i64().unwrap() as i32),
        }
    }
}
