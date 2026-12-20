//! Party orders submitted by 0x4d86d0. An empty attempt keeps the actor ready.
use super::{
    CombatRng, battle::PhysicalActor, magic::{SpellTargets, party_hp_effect}, timeline::ACTOR_SLOTS,
};
use crate::openpal3::{loaders::stats::StatsData, states::magic::MagicState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Confused,
    Berserk,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Order {
    Attack(usize),
    Cast { id: u32, rank: u8, targets: SpellTargets },
    Throw { id: u32, targets: SpellTargets },
}

pub(super) fn choose(
    actors: &[Option<PhysicalActor>; ACTOR_SLOTS],
    source: usize,
    control: Control,
    rest: [bool; ACTOR_SLOTS],
    rng: &mut CombatRng,
    magic: &MagicState,
    data: &StatsData,
    bag: &super::loot::BattleBag,
    timed: impl Fn(u32) -> bool,
) -> Option<Order> {
    let caster = actors[source].as_ref()?;
    let living = |i: usize| actors[i].as_ref().is_some_and(|a| {
        a.vitals.enabled && !a.vitals.removed && a.vitals.current.hp > 0
    });
    let attack = |i: usize| {
        (i != source && living(i) && rest[i]).then_some(Order::Attack(i))
    };
    if control == Control::Berserk {
        // 0x4d8af0 tests both party-side gates even for the source.
        // Only a successful order skips the second roll.
        for i in 0..ACTOR_SLOTS {
            if !living(i) {
                continue;
            }
            if i < 5 {
                for _ in 0..2 {
                    if rng.next_u15() % 10 >= 8 && let Some(order) = attack(i) {
                        return Some(order);
                    }
                }
            } else {
                // Enemy cache entry +0x690 starts at 100. Its first gate
                // draws once even though the second gate is unconditional.
                rng.next_u15();
                if let Some(order) = attack(i) {
                    return Some(order);
                }
            }
        }
        return None;
    }

    // The native loop breaks on a *removed* non-self slot, then rejects
    // that slot. With no removed slots only the 1024th sample survives.
    let mut target = 0;
    for _ in 0..1024 {
        target = rng.next_u15() as usize % ACTOR_SLOTS;
        if target != source && actors[target].as_ref().is_some_and(|a| a.vitals.removed) {
            return None;
        }
    }
    let victim = actors[target].as_ref()?;
    if victim.vitals.removed {
        return None;
    }
    let branch = rng.next_u15() % 11;
    match branch {
        3 | 10 => return attack(target),
        2 | 6 | 9 => {
            // 0x4da900 uses the mean HP of enabled enemies. 0x4da770
            // keeps the sampled slot, even when it is the user or an ally.
            let area = branch == 2;
            let (reference, targets) = if area {
                let mut count = 0;
                let mut sum = 0i32;
                for enemy in actors[5..].iter().flatten().filter(|a| a.vitals.enabled) {
                    count += 1;
                    sum = sum.wrapping_add(enemy.vitals.current.hp);
                }
                let mask = std::array::from_fn(|i| {
                    i >= 5 && actors[i].as_ref().is_some_and(|a| !a.vitals.removed)
                });
                (sum.checked_div(count).unwrap_or(0), SpellTargets::Group(mask))
            } else {
                if !living(target) {
                    return None;
                }
                (rng.next_u15() as i32 % victim.vitals.current.hp, SpellTargets::Single(target))
            };
            let id = bag.attack_item(data, area, reference, caster.vitals.maximum.hp)?;
            return timed(id).then_some(Order::Throw { id, targets });
        }
        _ => {}
    }
    let area = branch <= 1;
    let skill = matches!(branch, 1 | 5 | 8);
    let hp = if area {
        let mut sum = 0i32;
        let mut count = 0;
        for i in (5..ACTOR_SLOTS).filter(|&i| living(i)) {
            let vitals = &actors[i].as_ref()?.vitals;
            sum = sum.wrapping_add(if skill { vitals.maximum.hp } else { vitals.current.hp });
            count += 1;
        }
        sum.checked_div(count)?
    } else {
        if !living(target) {
            return None;
        }
        victim.vitals.current.hp
    };
    if hp <= 0 {
        return None;
    }
    // 0x4da1d0 and 0x4da350 draw even with an empty skill list.
    let reference = if skill { rng.next_u15() as i32 % hp } else { hp };
    let mut best = None;
    let mut distance = i32::MAX;
    for spell in data.magics() {
        if spell.kind != if skill { 0 } else { 2 }
            || spell.target_mode != if area { 4 } else { 3 }
            || spell.mp_cost > caster.vitals.current.mp || spell.qi_cost > caster.vitals.current.qi
            || !party_hp_effect(spell).is_some_and(|value| value < 0)
        {
            continue;
        }
        let Some(progress) = magic.progress(source as i32, spell.id) else { continue };
        if !timed(spell.id) {
            continue;
        }
        let amount = i32::from(spell.base_effect);
        // 0x4f57a0 compares a signed skill value, then stores the magnitude gap.
        let gap = ((if skill { amount } else { amount.abs() }) - reference).abs();
        if gap < distance {
            distance = (amount.abs() - reference).abs();
            best = Some((spell.id, progress.level.min(3) + 1));
        }
    }
    let (id, rank) = best?;
    let targets = if area {
        SpellTargets::Group(std::array::from_fn(|i| {
            i >= 5 && actors[i].as_ref().is_some_and(|a| !a.vitals.removed)
        }))
    } else {
        SpellTargets::Single(target)
    };
    Some(Order::Cast { id, rank, targets })
}
