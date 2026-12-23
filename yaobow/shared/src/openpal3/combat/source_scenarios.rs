//! End-to-end actor ownership tests with original models and links.
use super::*;
use crate::openpal3::combat::{
    loot::{StealPool, TheftReport},
    magic::SpellTargets,
    setup::BattleSetup,
};

#[test]
#[ignore = "requires PAL3_ASSET_PATH and the CPU animated-mesh backend"]
fn shipped_steal_and_weapon_theft_share_the_pool_and_notice_callbacks() {
    let assets = assets();
    let data = assets.stats_data();
    for (skill, full) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut host = party_host(&assets, pair(), |actors| {
            let hero = actors[0].as_mut().unwrap();
            hero.weapon_subtype = 2;
            hero.steal_chance_percent = 100;
            let victim = actors[5].as_mut().unwrap();
            victim.attributes.luck = 1;
            victim.steal_pool = StealPool {
                money: 87,
                item_id: 6113,
                item_count: 5,
            };
        });
        host.commands
            .battle_mut_for_test()
            .seed_decision_for_test(1);
        if skill {
            host.queued[0] = Some(
                host.commands
                    .queue_party_spell(0, data.magic(4101).unwrap(), 1, SpellTargets::Single(5))
                    .unwrap(),
            );
        } else {
            host.queue_attack(0, 5).unwrap();
        }
        let mut theft = None;
        let mut texts = Vec::new();
        for _ in 0..600 {
            // Occupy every free cell after the attack has already received
            // its group. Only the notice allocation is forced to fail here.
            if full && theft.is_none() && (host.casts[0].is_some() || host.melees[0].is_some()) {
                for _ in 0..host.free_notice_groups() {
                    host.present_theft(TheftReport {
                        money: 1,
                        item: None,
                        presented: true,
                    })
                    .unwrap();
                }
            }
            let step = tick(&mut host, 30.);
            for report in step
                .casts
                .iter()
                .filter_map(|(_, cast)| cast.callback.as_ref()?.effect.as_ref()?.theft)
                .chain(
                    step.melees
                        .iter()
                        .flat_map(|(_, attack)| &attack.hits)
                        .filter_map(|h| h.theft),
                )
            {
                assert!(theft.replace(report).is_none());
                assert_eq!(report.presented, !full);
                if !full {
                    assert_eq!(host.theft_group_count(), 1);
                }
            }
            if let Some(text) = host.theft_notice()
                && texts.last().map(String::as_str) != Some(text)
            {
                texts.push(text.to_owned());
            }
            if theft.is_some()
                && host.theft_group_count() == 0
                && host.casts[0].is_none()
                && host.melees[0].is_none()
                && host.queued[0].is_none()
            {
                break;
            }
        }
        let report = theft.unwrap();
        assert!(host.theft_notice().is_none());
        let b = host.commands.battle();
        let pool = b.actor(5).unwrap().steal_pool;
        assert!(pool.money < 87 && pool.item_count < 5);
        if full {
            assert_eq!(report, TheftReport::default());
            assert_eq!(b.money(), 5000);
            assert!(!b.item_bag.has_party_item(6113));
        } else {
            assert_eq!(report.money, 87 - pool.money);
            assert_eq!(report.item, Some((6113, 5 - pool.item_count)));
            assert_eq!(b.money(), 5000 + report.money);
            assert_eq!(
                b.item_bag.menu_entries().collect::<Vec<_>>(),
                vec![(6113, 5 - pool.item_count, None)]
            );
            assert_eq!(texts.len(), 2);
            assert!(texts[0].contains(&report.money.to_string()));
            assert!(texts[1].contains(&data.item(6113).unwrap().name));
            if skill {
                assert_eq!((report.money, report.item), (53, Some((6113, 5))))
            }
        }
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH and PAL3_ENEMY_ORACLE"]
fn shipped_b38_b39_swap_compares_slot_handoff_with_real_models() {
    let assets = assets();
    let data = assets.stats_data();
    let raw = std::path::PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap())
        .join("replacements.json");
    let cases: serde_json::Value = serde_json::from_slice(&std::fs::read(raw).unwrap()).unwrap();
    let mut formation = [None; ACTOR_SLOTS];
    formation[0] = Some(3);
    formation[10] = Some(6);
    for case in cases["regular"].as_array().unwrap() {
        let mut host = party_host(&assets, formation, |roster| {
            roster[10] = Some(BattleSetup::build_enemy(&data, 738).unwrap().0);
            let a = roster[0].as_mut().unwrap();
            a.role_id = Some(101);
            a.attributes = Attributes {
                hp: 10000,
                qi: 100,
                mp: 500,
                attack: 500,
                defense: 100,
                speed: 8,
                luck: 1,
                ..Default::default()
            };
            a.vitals.current = Resources {
                hp: 10000,
                qi: 100,
                mp: 500,
            };
            a.vitals.maximum = a.vitals.current;
        });
        let actors = std::array::from_fn(|i| host.commands.battle().actor(i).cloned());
        let mut battle = BattleState::new(actors, Opening::EnemiesReady, 7, 0);
        let (second, pattern, _) = BattleSetup::build_enemy(&data, 739).unwrap();
        battle.zhonglou_second_form = Some(Box::new((second, pattern)));
        battle.set_formation(formation, [AttackPattern::Single; ACTOR_SLOTS]);
        battle.set_arena_element(0);
        battle.timeline_mut().enable_patch_precision();
        host.commands = BattleCommands::new(battle);
        host.commands.set_running(true);
        host.enable_trial_casting(&assets).unwrap();
        host.time = 0.;
        host.elapsed = 0.;
        host.cast_effects = crate::openpal3::combat::cast_effects::CastEffects::new(0.);
        if case["hole"] == true {
            host.commands.earlier_confirm_for_test();
        }
        let mut terminal = BattleTerminal::new(Default::default());
        let magic = MagicState::default();
        let mut effects = 0;
        for (i, f) in case["frames"].as_array().unwrap().iter().enumerate() {
            let step = host.advance_trial(0.125, &mut terminal, &magic).unwrap();
            host.update_models(0.125);
            for (src, cast) in step.casts {
                assert_eq!((src, cast.spell_id), (10, 245));
                effects += usize::from(cast.callback.is_some_and(|cb| cb.effect.is_some()));
            }
            let b = host.commands.battle();
            let a = b.actor(10).unwrap();
            let observed = serde_json::json!([
                effects,
                a.role_id,
                a.vitals.current.mp,
                b.actor(0).unwrap().vitals.current.hp,
                b.rng().draws(),
                b.rng().state()
            ]);
            assert_eq!(
                observed,
                serde_json::json!([
                    f["effects"],
                    f["role"],
                    f["mp"],
                    f["party_hp"],
                    f["draws"],
                    f["state"]
                ]),
                "after {} hole {} frame {}",
                case["after"],
                case["hole"],
                i + 1
            );
            if case["after"] == i + 1 {
                host.commands.battle_mut_for_test().knockout_for_test(10, 0);
                host.commands.normalize_resources();
                host.apply_death_presentations().unwrap();
                assert!(host.zhonglou_models[5].is_none());
                assert_eq!(host.trial_enemy_profiles[10].unwrap().role_id, 739);
            }
        }
        for _ in 0..120 {
            if host.queued[10].is_none() && host.casts[10].is_none() {
                break;
            }
            tick(&mut host, 30.);
        }
        assert!(host.queued[10].is_none() && host.casts[10].is_none());
    }
}

#[test]
#[ignore = "requires PAL3_ASSET_PATH; tools/pal3_enemy_replacements.py --off-slot"]
fn shipped_b38_in_slot_five_preserves_its_neighbour() {
    use crate::openpal3::combat::CombatRng;
    use crate::openpal3::states::persistent_state::PersistentState;
    let assets = assets();
    let data = assets.stats_data();
    let save = PersistentState::new(String::new());
    let setup = BattleSetup::new(
        save.party(),
        save.stats(),
        &data,
        [Some(738), None, None, Some(7301), None, None],
        Opening::Normal,
        CombatRng::new(7),
        0,
    )
    .unwrap();
    let mut formation = pair();
    formation[1] = None;
    formation[8] = Some(4);
    let mut host = party_host(&assets, formation, |roster| {
        for i in [5, 8] {
            roster[i] = setup.battle.actor(i).cloned();
        }
    });
    host.commands.battle_mut_for_test().zhonglou_second_form = setup.battle.zhonglou_second_form;
    host.enable_trial_casting(&assets).unwrap();
    let before = host.commands.battle().rng().draws();
    let neighbour = host.arena.actor(8).unwrap();
    host.commands.battle_mut_for_test().knockout_for_test(5, 0);
    host.commands.normalize_resources();
    host.apply_death_presentations().unwrap();
    let battle = host.commands.battle();
    for (slot, id, hp) in [(5, 739, 35000), (8, 7301, 25)] {
        let actor = battle.actor(slot).unwrap();
        assert_eq!((actor.role_id, actor.vitals.current.hp), (Some(id), hp));
        assert!(actor.vitals.enabled && actor.death_credit.is_none());
        assert_eq!(host.trial_enemy_profiles[slot].unwrap().role_id, id);
    }
    assert_eq!(host.arena.actor(5).unwrap().name(), "trial-zhonglou-739-5");
    assert!(std::ptr::eq(&*host.arena.actor(8).unwrap(), &*neighbour));
    assert!(battle.actor(10).is_none());
    assert_eq!(battle.rng().draws(), before);
}
