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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openpal3::{
        combat::{battle::BattleState, timeline::Opening},
        loaders::stats::test_data_with_combat_items,
        states::{
            inventory::InventoryState,
            stats::{Attributes, Resources},
        },
    };
    use fileformats::pal3::gdb::ItemDefinition;
    use serde::Deserialize;
    use serde_json::json;
    use std::collections::BTreeSet;

    fn actor(maximum: i32) -> PhysicalActor {
        PhysicalActor::new(
            20,
            Attributes {
                hp: maximum,
                qi: 100,
                mp: 1000,
                speed: 8,
                ..Default::default()
            },
            Resources {
                hp: maximum,
                qi: 100,
                mp: 500,
            },
        )
    }

    fn allies() -> Roster {
        std::array::from_fn(|i| (i < 5).then(|| actor(400)))
    }

    fn definition(id: u32, kind: u8, target_mode: u8, value: i16) -> MagicDefinition {
        MagicDefinition {
            id,
            kind,
            target_mode,
            base_effect: value,
            usable_by: [true; 5],
            elements: [true, false, false, false, false],
            prerequisite: -1,
            ..Default::default()
        }
    }

    #[test]
    fn single_heal_skill_reads_magic_switch_but_revive_reads_skill_switch() {
        let mut skill = definition(4202, 0, 1, 50);
        skill.conditions[24] = 2;
        let data = test_data_with_combat_items(&[], &[skill], &[]);
        let mut magic = MagicState::default();
        assert!(magic.learn(1, 4202, &data));
        let mut actors = allies();
        let bag = BattleBag::default();
        for disabled in [false, true] {
            let v = &mut actors[2].as_mut().unwrap().vitals;
            v.current.hp = if disabled { 0 } else { 100 };
            v.enabled = !disabled;
            for magic_on in [false, true] {
                let flags = Tactics {
                    magic: magic_on,
                    skill: !magic_on,
                    ..Tactics::default()
                };
                let mut rng = CombatRng::new(1);
                let order = choose(
                    &actors,
                    1,
                    &mut rng,
                    &magic,
                    &data,
                    &bag,
                    |_| true,
                    flags,
                    None,
                );
                assert_eq!(order.is_some(), magic_on != disabled);
                if let Some(order) = order {
                    assert!(matches!(
                        order,
                        Order::Cast {
                            id: 4202,
                            rank: 1,
                            targets: SpellTargets::Single(2)
                        }
                    ));
                }
                assert_eq!(rng.draws(), 0);
            }
        }
    }

    #[test]
    fn group_priority_can_preempt_reviving_a_later_ally_and_keeps_the_cached_trigger() {
        let spells = [definition(324, 3, 2, 100), definition(320, 3, 2, 200)];
        let data = test_data_with_combat_items(&[], &spells, &[]);
        let mut magic = MagicState::default();
        for id in [320, 324] {
            assert!(magic.learn(0, id, &data));
        }
        let flags = Tactics {
            magic: true,
            ..Tactics::default()
        };
        let bag = BattleBag::default();
        let mut actors = allies();
        for i in [1, 2] {
            let v = &mut actors[i].as_mut().unwrap().vitals;
            v.current.hp = 0;
            v.enabled = false;
            v.removed = i == 2;
        }
        let cached = SupportPriorities::capture(&actors);
        assert!(cached.group);
        let check = |actors: &Roster, cache: Option<&SupportPriorities>| {
            choose(
                actors,
                0,
                &mut CombatRng::new(3),
                &magic,
                &data,
                &bag,
                |_| true,
                flags,
                cache,
            )
        };
        assert!(matches!(check(&actors, Some(&cached)),
            Some(Order::Cast { id: 324, targets: SpellTargets::Group(mask), .. })
            if mask[1] && !mask[2] && mask.iter().filter(|&&on| on).count() == 4));
        actors[1] = Some(actor(400));
        assert!(check(&actors, None).is_none());
        assert!(matches!(
            check(&actors, Some(&cached)),
            Some(Order::Cast { id: 324, .. })
        ));
    }

    #[test]
    fn medicine_ties_use_bag_order_and_revival_is_the_last_healing_resort() {
        let mut first = ItemDefinition {
            id: 6204,
            category: 1,
            use_scope: 1,
            ..Default::default()
        };
        first.modes[0] = 1;
        first.amounts[0] = 100;
        let mut revive = first.clone();
        revive.id = 6211;
        revive.conditions[24] = 2;
        revive.amounts[0] = 10;
        let mut second = first.clone();
        second.id = 6210;
        let data = test_data_with_combat_items(&[], &[], &[first, second, revive]);
        let mut actors = allies();
        actors[1].as_mut().unwrap().vitals.current.hp = 50;
        let mut bag = BattleBag::default();
        for id in [6211, 6210, 6204] {
            bag.receive(id, 1, &data);
        }
        for expected in [6210, 6204, 6211] {
            let order = choose(
                &actors,
                0,
                &mut CombatRng::new(1),
                &MagicState::default(),
                &data,
                &bag,
                |_| true,
                Tactics {
                    item: true,
                    ..Tactics::default()
                },
                None,
            );
            assert!(matches!(order,
                Some(Order::Throw { id, targets: SpellTargets::Single(1) }) if id == expected));
            assert!(bag.consume_one(expected));
        }
    }

    #[test]
    fn a_disabled_first_slot_still_allows_the_status_draw_but_loses_the_number() {
        let mut actors = allies();
        actors[0].as_mut().unwrap().vitals.enabled = false;
        actors[2].as_mut().unwrap().poison.active[3] = true;
        let priorities = SupportPriorities::capture(&actors);
        assert_eq!(priorities.harmful[2], Some(0));
        let mut rng = CombatRng::new(1);
        assert!(
            choose(
                &actors,
                1,
                &mut rng,
                &MagicState::default(),
                &test_data_with_combat_items(&[], &[], &[]),
                &BattleBag::default(),
                |_| true,
                Tactics::default(),
                Some(&priorities),
            )
            .is_none()
        );
        assert_eq!(rng.draws(), 1);
    }

    #[test]
    fn active_recovery_lock_expires_after_one_more_priority_update() {
        let mut actors = allies();
        actors[2].as_mut().unwrap().vitals.current.hp = 10;
        let mut cache = SupportPriorities::capture(&actors);
        let key = SupportKey::new(Need::Single, 2);
        cache.register(key, 22);
        assert!(cache.wounded[2]);
        cache.refresh(&actors, |id| id == 22);
        assert!(!cache.wounded[2]);
        cache.refresh(&actors, |_| false);
        assert!(!cache.wounded[2]);
        cache.refresh(&actors, |_| false);
        assert!(cache.wounded[2]);
        // An order removed before the first update was never locked.
        cache.register(key, 23);
        cache.refresh(&actors, |_| false);
        assert!(cache.wounded[2]);
    }

    #[test]
    #[ignore = "requires PAL3_REPEAT_ORACLE from tools/pal3_party_repeat.py"]
    fn pc_party_support_pending_order_lifetime_matches_x86() {
        #[derive(Deserialize)]
        struct Observations {
            cache: Vec<(usize, String, usize, usize, Vec<[i32; 4]>)>,
        }
        let raw = std::fs::read(std::env::var("PAL3_REPEAT_ORACLE").unwrap()).unwrap();
        let oracle: Observations = serde_json::from_slice(&raw).unwrap();
        assert_eq!(oracle.cache.len(), 60);
        for (j, tag, target, keep, rows) in oracle.cache {
            let mut b = BattleState::new(allies(), Opening::PartyReady, 1, 0);
            let need = match tag.as_str() {
                "heal" => {
                    b.actor_mut_for_test(target).vitals.current.hp = 30;
                    Need::Single
                }
                "group" => {
                    b.actor_mut_for_test(1).vitals.current.hp = 30;
                    b.actor_mut_for_test(2).vitals.current.hp = 10;
                    Need::Group
                }
                "revive" => {
                    let v = &mut b.actor_mut_for_test(target).vitals;
                    v.current.hp = 0;
                    v.enabled = false;
                    Need::Revive
                }
                "cure" => {
                    assert!(b.apply_party_condition(target, 14, true));
                    Need::Cure(14)
                }
                _ => unreachable!(),
            };
            let actors = std::array::from_fn(|i| b.actor(i).cloned());
            let mut cache = SupportPriorities::capture(&actors);
            let key = SupportKey::new(need, target);
            assert_eq!(rows.len(), keep + 4);
            for (step, [priority, handle, locked, status]) in rows.into_iter().enumerate() {
                match step {
                    0 => {}
                    1 => cache.register(key, 1),
                    _ => cache.refresh(&actors, |id| id == 1 && step < 2 + keep),
                }
                let available = match need {
                    Need::Single => cache.wounded[target],
                    Need::Group => cache.group,
                    Need::Revive => cache.revive[target],
                    Need::Cure(_) => cache.harmful[target] == Some(status as usize),
                };
                assert_eq!(available, priority < 100, "role {j} {tag} step {step}");
                assert_eq!(cache.pending[key.0].unwrap_or(0), handle as u64);
                assert_eq!(cache.locked[key.0], locked != 0);
            }
        }
    }

    type Unit = (usize, i32, i32, bool, bool, Vec<usize>);
    type Packet = (u32, u32, u8, i32, [u8; ACTOR_SLOTS]);

    #[derive(Deserialize)]
    struct Inputs {
        source: usize,
        known: Vec<[u32; 3]>,
        bag: Vec<u32>,
        units: Vec<Unit>,
        money: i32,
        qi: i32,
        mp: i32,
    }

    #[derive(Deserialize)]
    struct PickCase {
        #[serde(flatten)]
        input: Inputs,
        picks: Vec<(usize, usize, i32, u32)>,
    }

    #[derive(Deserialize)]
    struct Decision {
        #[serde(flatten)]
        input: Inputs,
        tag: String,
        flags: u8,
        seed: u32,
        delta: Vec<Unit>,
        cache: [(bool, bool, Option<usize>); 5],
        group: bool,
        order: Option<Packet>,
        draws: u32,
        end: u32,
    }

    #[derive(Deserialize)]
    struct Snapshot {
        cases: Vec<PickCase>,
        orders: Vec<Decision>,
        entrances: Vec<serde_json::Value>,
    }

    fn pc_data() -> (StatsData, Snapshot) {
        use common::store_ext::StoreExt2;
        let vfs = packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None);
        let data = StatsData::load(
            &vfs.read_to_end("/basedata/basedata/cbdata/PAL3_Softstar.gdb")
                .unwrap(),
            &vfs.read_to_end_from_gbk("/basedata/basedata/datascript/combat.ini")
                .unwrap(),
        )
        .unwrap();
        let raw = std::fs::read(std::env::var("PAL3_SUPPORT_ORACLE").unwrap()).unwrap();
        (data, serde_json::from_slice(&raw).unwrap())
    }

    impl Inputs {
        fn build(&self, data: &StatsData, delta: &[Unit]) -> (BattleState, Roster, MagicState) {
            let mut save = json!({"learned":[{}, {}, {}, {}, {}]});
            for &[id, rank, uses] in &self.known {
                save["learned"][self.source][id.to_string()] = json!({"level":rank-1,"uses":uses});
            }
            let magic = serde_json::from_value(save).unwrap();
            let mut inventory = InventoryState::default();
            for &id in &self.bag {
                inventory.add_stack(id, 1);
            }
            let units: Vec<_> = self
                .units
                .iter()
                .map(|u| delta.iter().find(|d| u.0 == d.0).unwrap_or(u))
                .collect();
            let mut actors = std::array::from_fn(|_| None);
            for &&(i, _, max, _, _, _) in &units {
                actors[i] = Some(actor(max));
            }
            let mut b = BattleState::new(actors, Opening::PartyReady, 1, self.money);
            b.item_bag.load(&inventory, data);
            for &(i, hp, _, enabled, removed, ref status) in units {
                for &n in status {
                    b.apply_party_condition(i, n, true);
                }
                // Raw priority snapshots can intentionally disagree with
                // current HP, especially conditions 24 and 25.
                let actor = b.actor_mut_for_test(i);
                actor.poison.active = std::array::from_fn(|idx| status.contains(&(idx + 1)));
                actor.vitals.current.hp = hp;
                actor.vitals.enabled = enabled;
                actor.vitals.removed = removed;
            }
            let v = &mut b.actor_mut_for_test(self.source).vitals;
            v.current.mp = self.mp;
            v.current.qi = self.qi;
            let actors = std::array::from_fn(|i| b.actor(i).cloned());
            (b, actors, magic)
        }
    }

    fn packet(order: Order) -> Packet {
        let (op, id, rank, targets) = match order {
            Order::Attack(_) => panic!("physical attack selected by the rescue controller"),
            Order::Cast { id, rank, targets } => {
                (if id < 4100 { 0x105 } else { 0x104 }, id, rank, targets)
            }
            Order::Throw { id, targets } => (0x106, id, 1, targets),
        };
        match targets {
            SpellTargets::Single(i) => (op, id, rank, i as i32, [0; ACTOR_SLOTS]),
            SpellTargets::Group(mask) => (op, id, rank, -1, mask.map(u8::from)),
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_SUPPORT_ORACLE from pal3_party_support.py"]
    fn pc_party_support_all_candidate_ids_match_x86() {
        let (data, snapshot) = pc_data();
        assert_eq!(snapshot.cases.len(), 626);
        let mut items = BTreeSet::new();
        let mut spells = BTreeSet::new();
        let mut n = 0;
        for (index, case) in snapshot.cases.iter().enumerate() {
            let (state, actors, magic) = case.input.build(&data, &[]);
            let source = case.input.source;
            if case.input.known.len() == 1 {
                spells.insert((source, case.input.known[0][0]));
            } else if case.input.bag.len() == 1 {
                items.insert(case.input.bag[0]);
            }
            let available = |id| {
                data.magic(id)
                    .is_none_or(|spell| state.party_extra_available(source, spell))
            };
            let options = Options {
                actors: &actors,
                source,
                magic: &magic,
                data: &data,
                bag: &state.item_bag,
                available: &available,
            };
            for &(method, need, reference, expected) in &case.picks {
                let method = [Method::Spell, Method::Skill, Method::Item][method];
                let need = [
                    Need::Revive,
                    Need::Group,
                    Need::Single,
                    Need::Cure(reference as usize),
                ][need];
                let value = if matches!(need, Need::Cure(_)) {
                    0
                } else {
                    reference
                };
                assert_eq!(
                    options.pick(method, need, value).map_or(0, |(id, _)| id),
                    expected,
                    "case {index} role {source} {method:?} {need:?} reference {value}"
                );
                n += 1;
            }
        }
        assert_eq!((spells.len(), items.len(), n), (163, 408, 11578));
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH and PAL3_SUPPORT_ORACLE from pal3_party_support.py"]
    fn pc_party_support_priorities_rng_and_orders_match_x86() {
        let (data, snapshot) = pc_data();
        assert_eq!(snapshot.entrances.len(), 80);
        assert_eq!(snapshot.orders.len(), 1233);
        let mut sent = 0;
        for (index, row) in snapshot.orders.iter().enumerate() {
            let source = row.input.source;
            let tag = &row.tag;
            let (_, initial, _) = row.input.build(&data, &[]);
            let cache = SupportPriorities::capture(&initial);
            for i in 0..5 {
                assert_eq!(
                    (cache.revive[i], cache.wounded[i], cache.harmful[i]),
                    row.cache[i],
                    "case {index} {tag} slot {i}"
                );
            }
            assert_eq!(cache.group, row.group, "case {index} {tag}");
            let (state, actors, magic) = row.input.build(&data, &row.delta);
            let flags = Tactics {
                magic: row.flags & 1 != 0,
                skill: row.flags & 2 != 0,
                item: row.flags & 4 != 0,
                automatic: true,
                support_first: true,
                attack: false,
            };
            let mut rng = CombatRng::new(row.seed);
            let order = choose(
                &actors,
                source,
                &mut rng,
                &magic,
                &data,
                &state.item_bag,
                |id| {
                    data.magic(id)
                        .is_none_or(|spell| state.party_extra_available(source, spell))
                },
                flags,
                Some(&cache),
            );
            assert_eq!(
                order.map(packet),
                row.order,
                "case {index} {tag} role {source} {flags:?}"
            );
            assert_eq!(
                (rng.draws(), rng.state()),
                (row.draws, row.end),
                "case {index} {tag} role {source} {flags:?}"
            );
            sent += usize::from(order.is_some());
        }
        assert_eq!(sent, 555);
    }
}
