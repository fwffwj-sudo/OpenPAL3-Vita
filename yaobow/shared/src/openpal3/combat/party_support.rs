//! Party recovery orders from 0x4d8760. The controller tests slots in order.
//! It never reserves an item or pays for a spell while comparing candidates.
use super::{
    CombatRng,
    automatic::{Control, Order},
    battle::PhysicalActor,
    loot::BattleBag,
    magic::SpellTargets,
    tactics::Tactics,
    timeline::ACTOR_SLOTS,
};
use crate::openpal3::{loaders::stats::StatsData, states::magic::MagicState};
use fileformats::pal3::gdb::MagicDefinition;

type Roster = [Option<PhysicalActor>; ACTOR_SLOTS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SupportKey(usize);

impl SupportKey {
    fn new(need: Need, target: usize) -> Self {
        Self(match need {
            Need::Group => 15,
            Need::Revive => target,
            Need::Single => 5 + target,
            Need::Cure(_) => 10 + target,
        })
    }
}

/// Snapshot 0x4d94f0 before the ready-slot scan. Later poison, recovery
/// or death can change live vitals without changing these priorities.
#[derive(Clone, Debug)]
pub(super) struct SupportPriorities {
    revive: [bool; 5],
    wounded: [bool; 5],
    harmful: [Option<usize>; 5],
    group: bool,
    pending: [Option<u64>; 16],
    locked: [bool; 16],
}

impl SupportPriorities {
    pub(super) fn capture(actors: &Roster) -> Self {
        let slot_zero = actors[0].as_ref().is_some_and(|a| a.vitals.enabled);
        let wounded = std::array::from_fn(|i| {
            actors[i].as_ref().is_some_and(|a| {
                // 0x4f3a50 counts bands 3..5, including removed and disabled slots.
                let v = &a.vitals;
                v.current.hp != v.maximum.hp
                    && (v.current.hp < v.maximum.hp / 2 || v.current.hp > v.maximum.hp)
            })
        });
        Self {
            revive: std::array::from_fn(|i| actors[i].as_ref().is_some_and(|a| !a.vitals.enabled)),
            wounded,
            harmful: std::array::from_fn(|i| {
                let actor = actors[i].as_ref()?;
                // 0x4f3c70 tests the target. 0x4f3dc0 tests *slot zero*
                // before looking up the first harmful number. Zero still
                // participates in the probability check.
                first_harmful(actor).map(|number| if slot_zero { number } else { 0 })
            }),
            group: wounded.iter().filter(|&&v| v).count() >= 2,
            pending: [None; 16],
            locked: [false; 16],
        }
    }

    /// 0x515b20 returns a handle, not a queue index. A second decision
    /// before the next 0x4d7100 may overwrite it for the same priority.
    pub(super) fn register(&mut self, key: SupportKey, id: u64) {
        self.pending[key.0] = Some(id);
    }

    /// 0x4d94f0 runs before 0x4d93d0. Even a handle which just finished
    /// suppresses one more update if it was active on the last check.
    pub(super) fn refresh(&mut self, actors: &Roster, active: impl Fn(u64) -> bool) {
        let mut next = Self::capture(actors);
        for (i, pending) in self.pending.iter().copied().enumerate() {
            let Some(id) = pending else { continue };
            if i != 15 && actors[i % 5].is_none() {
                next.pending[i] = pending;
                next.locked[i] = self.locked[i];
                continue;
            }
            let live = active(id);
            if live {
                next.pending[i] = Some(id);
                next.locked[i] = true;
            }
            if self.locked[i] || live {
                match i {
                    0..5 => next.revive[i] = false,
                    5..10 => next.wounded[i - 5] = false,
                    10..15 => next.harmful[i - 10] = None,
                    _ => next.group = false,
                }
            }
        }
        *self = next;
    }
}

fn first_harmful(actor: &PhysicalActor) -> Option<usize> {
    if let Some(index) = actor.poison.active.iter().position(|&on| on) {
        return Some(index + 1);
    }
    if let Some((status, _)) = actor
        .spell_statuses()
        .find(|&(status, _)| matches!(status as usize, 7 | 9 | 11 | 13))
    {
        return Some(status as usize);
    }
    if let Some(index) = actor.first_harmful_control() {
        return Some(index + 1);
    }
    if actor.low_hp_latched {
        return Some(24);
    }
    actor.death_condition.then_some(25)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Method {
    Spell,
    Skill,
    Item,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Need {
    Revive,
    Group,
    Single,
    Cure(usize),
}

impl Need {
    fn methods(self) -> [Method; 3] {
        use Method::*;
        if self == Self::Revive {
            [Skill, Spell, Item]
        } else {
            [Spell, Skill, Item]
        }
    }

    fn matches(self, conditions: &[i16], healing: bool) -> bool {
        let number = match self {
            Self::Group | Self::Single => return healing,
            Self::Revive => 25,
            Self::Cure(n) => n,
        };
        number.checked_sub(1).and_then(|i| conditions.get(i)) == Some(&2)
    }
}

/// Order within the six rows populated by 0x40ec20. The stored wind and
/// thunder flags are reversed relative to their positions in this table.
pub(super) fn catalog_row(spell: &MagicDefinition) -> usize {
    if spell.elements.iter().filter(|&&v| v).count() > 1 {
        5
    } else {
        [0, 1, 3, 2, 4]
            .iter()
            .position(|&i| spell.elements[i])
            .unwrap_or(5)
    }
}

struct Options<'a> {
    actors: &'a Roster,
    source: usize,
    magic: &'a MagicState,
    data: &'a StatsData,
    bag: &'a BattleBag,
    // The caller supplies the animation gate and any extra gold/gu checks.
    available: &'a dyn Fn(u32) -> bool,
}

impl Options<'_> {
    /// Each comparison is against the base GDB value, before level,
    /// formation, equipment and percentage modifiers. A tie keeps the
    /// first native catalog slot or bag stack.
    fn pick(&self, method: Method, need: Need, reference: i32) -> Option<(u32, u8)> {
        let source = self.source;
        let caster = self.actors[source].as_ref()?;
        let v = &caster.vitals;
        if !v.enabled || v.removed {
            return None;
        }
        let area = need == Need::Group;
        if method == Method::Item {
            if caster.item_sealed() {
                return None;
            }
            return self
                .bag
                .usable_ids()
                .filter_map(|id| {
                    let item = self.data.item(id)?;
                    let mode = item.modes[0];
                    let amount = i32::from(item.amounts[0]);
                    let healing = item.category == 1 && (mode == 2 || (mode < 2 && amount > 0));
                    if matches!((area, item.use_scope), (false, 2 | 4) | (true, 1 | 3))
                        || !need.matches(&item.conditions, healing)
                        || !(self.available)(id)
                    {
                        return None;
                    }
                    let heal = matches!(need, Need::Group | Need::Single);
                    // 0x4f4c80 uses the caster, not the selected recipient.
                    let mut estimate = match mode {
                        0 => amount,
                        1 => v.maximum.hp.wrapping_mul(amount) / 100,
                        2 if heal => v.maximum.hp.wrapping_sub(v.current.hp),
                        _ => 0,
                    };
                    // Revivers remain selectable as last-resort healing items.
                    if heal && item.conditions[24] == 2 {
                        estimate = estimate.wrapping_add(100_000);
                    }
                    Some((id, estimate.wrapping_abs().abs_diff(reference)))
                })
                .min_by_key(|&(_, gap)| gap)
                .map(|(id, _)| (id, 1));
        }

        let skill = method == Method::Skill;
        if !skill && caster.silenced() {
            return None;
        }
        self.data
            .magics()
            .filter_map(|spell| {
                if !spell.usable_by[source]
                    || (spell.kind == 0) != skill
                    || spell.target_mode != if area { 2 } else { 1 }
                    || if skill {
                        spell.qi_cost > v.current.qi
                    } else {
                        spell.mp_cost > v.current.mp
                    }
                {
                    return None;
                }
                // 0x4f4da0 accepts all kind 3 spells, including cures with
                // zero HP and revivers. 0x4f55d0 requires positive skill HP.
                let amount = i32::from(spell.base_effect);
                if !need.matches(
                    &spell.conditions,
                    if skill { amount > 0 } else { spell.kind == 3 },
                ) || !(self.available)(spell.id)
                {
                    return None;
                }
                let progress = self.magic.progress(source as i32, spell.id)?;
                let row = if skill { 0 } else { catalog_row(spell) };
                let rank = if skill { 1 } else { progress.level.min(3) + 1 };
                Some(((amount.abs_diff(reference), row, spell.id), rank))
            })
            .min_by_key(|&(key, _)| key)
            .map(|((_, _, id), rank)| (id, rank))
    }

    fn attempt(&self, method: Method, need: Need, target: usize, flags: Tactics) -> Option<Order> {
        use Method::*;
        let caster = self.actors[self.source].as_ref()?;
        let allowed = match method {
            Spell => flags.magic,
            // 0x4d9f50 alone reads the spell checkbox at +569 for a skill.
            Skill if need == Need::Single => flags.magic,
            Skill => flags.skill,
            Item => flags.item,
        };
        match caster.automatic_control() {
            Some(Control::Berserk) => return None,
            None if !allowed => return None,
            _ => {}
        }
        let v = &self.actors[target].as_ref()?.vitals;
        let reference = match need {
            Need::Group => {
                let mut count = 0;
                let mut missing = 0i32;
                for a in self.actors[..5]
                    .iter()
                    .flatten()
                    .filter(|a| a.vitals.enabled)
                {
                    let v = &a.vitals;
                    count += 1;
                    missing = missing.wrapping_add(v.maximum.hp.wrapping_sub(v.current.hp));
                }
                missing.checked_div(count).unwrap_or(99_999)
            }
            Need::Revive if !v.enabled => caster.vitals.maximum.hp,
            Need::Single if v.enabled => v.maximum.hp.wrapping_sub(v.current.hp),
            Need::Cure(_) if v.enabled => 0,
            _ => return None,
        };
        let (id, rank) = self.pick(method, need, reference)?;
        let targets = if need == Need::Group {
            SpellTargets::Group(std::array::from_fn(|i| {
                i < 5 && self.actors[i].as_ref().is_some_and(|a| !a.vitals.removed)
            }))
        } else {
            SpellTargets::Single(target)
        };
        Some(match method {
            Item => Order::Throw { id, targets },
            Spell | Skill => Order::Cast { id, rank, targets },
        })
    }
}

/// 0x4d86d0 owns the +56c switch, fallback attack and source readiness.
/// Confusion chooses exactly one method per occupied slot, including foes.
#[cfg(test)]
pub(super) fn choose(
    actors: &Roster,
    source: usize,
    rng: &mut CombatRng,
    magic: &MagicState,
    data: &StatsData,
    bag: &BattleBag,
    timed: impl Fn(u32) -> bool,
    flags: Tactics,
    cache: Option<&SupportPriorities>,
) -> Option<Order> {
    choose_tagged(actors, source, rng, magic, data, bag, timed, flags, cache)
        .map(|(order, _)| order)
}

pub(super) fn choose_tagged(
    actors: &Roster,
    source: usize,
    rng: &mut CombatRng,
    magic: &MagicState,
    data: &StatsData,
    bag: &BattleBag,
    timed: impl Fn(u32) -> bool,
    flags: Tactics,
    cache: Option<&SupportPriorities>,
) -> Option<(Order, Option<SupportKey>)> {
    if source >= 5 {
        return None;
    }
    let caster = actors[source].as_ref()?;
    let confused = caster.automatic_control() == Some(Control::Confused);
    let fresh;
    let priorities = match cache {
        Some(snapshot) => snapshot,
        None => {
            fresh = SupportPriorities::capture(actors);
            &fresh
        }
    };
    let options = Options {
        actors,
        source,
        magic,
        data,
        bag,
        available: &timed,
    };
    for (i, slot) in actors.iter().enumerate() {
        let Some(target) = slot else { continue };
        if confused {
            let branch = rng.next_u15() as usize & 63;
            let need = match branch {
                0..=2 => Need::Revive,
                3..=5 => Need::Group,
                6..=8 => Need::Single,
                _ => continue,
            };
            if let Some(order) = options.attempt(need.methods()[branch % 3], need, i, flags) {
                return Some((order, None));
            }
            continue;
        }
        let try_all = |need: Need| {
            need.methods()
                .into_iter()
                .find_map(|method| options.attempt(method, need, i, flags))
                .map(|order| (order, Some(SupportKey::new(need, i))))
        };
        if i < 5
            && priorities.revive[i]
            && let Some(order) = try_all(Need::Revive)
        {
            return Some(order);
        }
        if !target.vitals.enabled || target.vitals.removed {
            continue;
        }
        if priorities.group
            && let Some(order) = try_all(Need::Group)
        {
            return Some(order);
        }
        if i >= 5 {
            continue;
        }
        if priorities.wounded[i]
            && let Some(order) = try_all(Need::Single)
        {
            return Some(order);
        }
        if let Some(status) = priorities.harmful[i]
            && rng.next_u15() & 1023 < 512
            && let Some(order) = try_all(Need::Cure(status))
        {
            return Some(order);
        }
    }
    None
}
