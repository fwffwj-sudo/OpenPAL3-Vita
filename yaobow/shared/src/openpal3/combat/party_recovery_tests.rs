//! Compare packet backups, repeated selections and post-admission changes
//! through the native group 17 callback. No fake predecoded recovery effects.
use super::*;
use crate::openpal3::combat::{
    commands::{ActionId, party_commands::ManualStep},
    tactics::TacticShortcuts,
};

const REST: [bool; ACTOR_SLOTS] = [true; ACTOR_SLOTS];
type Shape = (i32, Mask, bool);
type Balance = (Option<i32>, Option<u8>);
type Outcome = ([(i32, i32, i32, u8, u32, i32, i32, u8); 7], u32, u32);
type Stock = (
    u32,
    Option<i32>,
    u8,
    bool,
    Shape,
    Shape,
    Balance,
    [f32; 3],
    Vec<u8>,
    Outcome,
);
type Pair = (u32, Balance, [f32; 3], Vec<u8>, Vec<u8>, Outcome);
type Medicine = (u32, String, Shape, [f32; 3], Vec<u8>, Outcome);

#[derive(Deserialize)]
struct RecoveryOracle {
    stocks: Vec<Stock>,
    competing: Vec<Pair>,
    recovery: Vec<Medicine>,
}

fn recovery_oracle() -> (StatsData, RecoveryOracle) {
    let bytes = std::fs::read(std::env::var("PAL3_PARTY_RECOVERY_ORACLE").unwrap()).unwrap();
    (retail_stats(), serde_json::from_slice(&bytes).unwrap())
}

fn load_bag(
    battle: &mut BattleState,
    data: &StatsData,
    id: u32,
    count: Option<i32>,
    uses: u8,
) -> PersistentState {
    let mut save = PersistentState::new(PAL3_APP_NAME.into());
    if let Some(n) = count {
        assert!(save.add_item(id as i32, n, data));
    }
    if save.inventory().pearl_uses.remaining(id).is_some() {
        for _ in uses..3 {
            assert!(save.spend_attack_item(id));
        }
    }
    battle.item_bag.load(save.inventory(), data);
    save
}

fn initial(data: &StatsData, id: u32) -> BattleCommands {
    let mut b = state(false);
    b.actor_mut_for_test(1).vitals.current.hp = 100;
    b.actor_mut_for_test(10).vitals.current.hp = 500;
    load_bag(&mut b, data, id, Some(1), 1);
    let mut commands = BattleCommands::new(b);
    commands.set_running(true);
    commands
}

fn choose(commands: &mut BattleCommands, data: &StatsData, id: u32, source: usize) -> ActionId {
    let item = data.item(id).unwrap();
    let target = match item.use_scope {
        1 => Some(4),
        3 => Some(10),
        4 => None,
        _ => unreachable!(),
    };
    commands.queue_party_item(source, item, target).unwrap()
}

fn replay(commands: &mut BattleCommands, data: &StatsData) -> ActionId {
    commands.shortcuts(TacticShortcuts {
        repeat: true,
        ..Default::default()
    });
    match commands
        .manual_step(0, REST, &MagicState::default(), data)
        .unwrap()
    {
        ManualStep::Continue(Some(action)) => action,
        _ => panic!("expected a repeated item or fallback attack"),
    }
}

fn destinations((anchor, mask, area): Shape) -> SpellTargets {
    if !area && anchor >= 0 {
        SpellTargets::Single(anchor as usize)
    } else {
        SpellTargets::Group(mask.map(|value| value != 0))
    }
}

fn balance(save: &PersistentState, b: &BattleState, id: u32, expected: Balance, ctx: &str) {
    let inventory = save.inventory();
    let count = inventory.contains(id).then(|| inventory.quantity(id));
    assert_eq!(
        (count, inventory.pearl_uses.remaining(id)),
        expected,
        "{ctx}"
    );
    let line = b.item_bag.menu_entries().find(|row| row.0 == id);
    assert_eq!(line, expected.0.map(|n| (id, n, expected.1)), "{ctx}");
}

fn effect(
    commands: &mut BattleCommands,
    data: &StatsData,
    action: ActionId,
    times: [f32; 3],
    hits: Vec<u8>,
    rest: [bool; ACTOR_SLOTS],
    ctx: &str,
) {
    commands
        .start_spell_presentation(action, timing(times))
        .unwrap();
    assert!(hits.len() <= 3);
    let mut fired = 0;
    for (i, hit) in hits.into_iter().enumerate() {
        let t = [0., times[2], times[2] + 1.][i];
        let step = commands
            .advance_spell_presentation(action, t, animation(true), rest, data)
            .unwrap_or_else(|err| panic!("{ctx} callback {i} {err:?}"));
        assert_eq!(step.effect.is_some(), hit != 0, "{ctx} callback {i}");
        fired += usize::from(step.effect.is_some());
    }
    assert_eq!(fired, 1, "{ctx}");
}

fn outcome(b: &BattleState, expected: Outcome, ctx: &str) {
    let actors = [0, 1, 2, 3, 4, 9, 10].map(|i| {
        let actor = b.actor(i).unwrap();
        let (hp, enabled, flags) = party_cast_tests::snapshot(actor);
        let v = actor.vitals.current;
        let meter = b.timeline().meter(i).unwrap();
        (
            hp,
            v.qi,
            v.mp,
            enabled,
            flags,
            meter.ready,
            meter.action,
            u8::from(meter.preparing),
        )
    });
    assert_eq!(actors, expected.0, "{ctx}");
    assert_eq!(
        (b.rng.draws(), b.rng.state()),
        (expected.1, expected.2),
        "{ctx}"
    );
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_RECOVERY_ORACLE from pal3_party_recovery.py"]
fn pc_party_recovery_stock_changes_and_reacquisition_match_x86() {
    let (data, oracle) = recovery_oracle();
    assert_eq!(oracle.stocks.len(), 438);
    let mut accepted = 0;
    for (id, count, uses, allowed, first, second, after, times, hits, result) in oracle.stocks {
        let ctx = format!("ID {id} count {count:?} uses {uses}");
        let mut commands = initial(&data, id);
        let original = choose(&mut commands, &data, id, 0);
        commands.cancel(original).unwrap();
        load_bag(commands.battle_mut_for_test(), &data, id, count, uses);
        let a = replay(&mut commands, &data);
        assert_eq!(commands.spell_action(a).is_ok(), allowed, "{ctx}");
        if allowed {
            accepted += 1;
            assert_eq!(
                commands.spell_targets(a),
                Some(destinations(first)),
                "{ctx}"
            );
        } else {
            // 0x4d8f20 parameter zero does not overwrite the backup.
            assert_eq!(
                commands.attack_targets_for_protection(a),
                1 << first.0,
                "{ctx}"
            );
        }
        commands.cancel(a).unwrap();
        load_bag(commands.battle_mut_for_test(), &data, id, Some(1), 1);
        let b = replay(&mut commands, &data);
        assert_eq!(commands.spell_action(b), Ok((0, id)), "{ctx}");
        assert_eq!(
            commands.spell_targets(b),
            Some(destinations(second)),
            "{ctx}"
        );
        // The stack changed a second time after the successful 0x4f7500.
        let mut save = load_bag(commands.battle_mut_for_test(), &data, id, count, uses);
        let events = commands.advance_to(0.).unwrap();
        let paid = events.contains(&CommandEvent::AttackItemSpent {
            source: 0,
            item_id: id,
        });
        let expected = if after.1.is_some() {
            uses != 0
        } else {
            count.is_some()
        };
        assert_eq!(paid, expected, "{ctx}");
        assert_eq!(save.spend_attack_item(id), paid, "{ctx}");
        balance(&save, commands.battle(), id, after, &ctx);
        effect(&mut commands, &data, b, times, hits, REST, &ctx);
        balance(&save, commands.battle(), id, after, &ctx);
        outcome(commands.battle(), result, &ctx);
    }
    assert_eq!(accepted, 132);
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_RECOVERY_ORACLE from pal3_party_recovery.py"]
fn pc_party_recovery_two_orders_share_the_last_use_match_x86() {
    let (data, oracle) = recovery_oracle();
    assert_eq!(oracle.competing.len(), 59);
    for (id, after, times, first, second, result) in oracle.competing {
        let ctx = format!("ID {id} competing for last use");
        let mut commands = initial(&data, id);
        let a = choose(&mut commands, &data, id, 0);
        let b = choose(&mut commands, &data, id, 1);
        let mut save = load_bag(commands.battle_mut_for_test(), &data, id, Some(1), 1);
        let events = commands.advance_to(0.).unwrap();
        assert!(
            events.contains(&CommandEvent::AttackItemSpent {
                source: 0,
                item_id: id
            }),
            "{ctx}"
        );
        assert!(
            !events.contains(&CommandEvent::AttackItemSpent {
                source: 1,
                item_id: id
            }),
            "{ctx}"
        );
        assert!(save.spend_attack_item(id));
        balance(&save, commands.battle(), id, after, &ctx);
        effect(&mut commands, &data, a, times, first, REST, &ctx);
        effect(&mut commands, &data, b, times, second, REST, &ctx);
        balance(&save, commands.battle(), id, after, &ctx);
        outcome(commands.battle(), result, &ctx);
    }
}

fn perturb(b: &mut BattleState, mode: &str) {
    match mode {
        "normal" | "force" | "moving" | "edge" => {}
        "dead" => target(b, 4, 2),
        "off" => target(b, 4, 6),
        "removed" => target(b, 4, 3),
        "escaping" => target(b, 4, 4),
        "dying" => target(b, 4, 5),
        "full" => {
            let actor = b.actor_mut_for_test(4);
            actor.vitals.current.hp = 10000;
            actor.vitals.current.mp = 1000;
        }
        "ties" => b.actor_mut_for_test(2).vitals.current.hp = 100,
        "force_poison" => {
            assert!(b.apply_party_condition(4, 2, true));
            assert!(b.apply_party_condition(1, 4, true));
        }
        "force_only_body" => {
            for i in 1..5 {
                target(b, i, 6);
            }
            target(b, 0, 4);
        }
        _ => {
            let flag = mode.strip_prefix("status_").unwrap().parse().unwrap();
            assert!(b.apply_party_condition(4, flag, true));
        }
    }
}

#[test]
#[ignore = "needs PAL3_ASSET_PATH and PAL3_PARTY_RECOVERY_ORACLE from pal3_party_recovery.py"]
fn pc_party_recovery_target_changes_and_revival_match_x86() {
    let (data, oracle) = recovery_oracle();
    assert_eq!(oracle.recovery.len(), 1496);
    for (id, mode, chosen, times, hits, result) in oracle.recovery {
        let ctx = format!("ID {id} {mode}");
        let mut commands = initial(&data, id);
        let original = choose(&mut commands, &data, id, 0);
        commands.cancel(original).unwrap();
        if mode.starts_with("force") || mode == "ties" {
            commands.restore_session(commands.party_session());
        }
        let late = mode.strip_prefix("after_");
        if late.is_none() {
            perturb(commands.battle_mut_for_test(), &mode);
        }
        let action = replay(&mut commands, &data);
        assert_eq!(commands.spell_action(action), Ok((0, id)), "{ctx}");
        assert_eq!(
            commands.spell_targets(action),
            Some(destinations(chosen)),
            "{ctx}"
        );
        if let Some(change) = late {
            perturb(commands.battle_mut_for_test(), change);
        }
        let events = commands.advance_to(0.).unwrap();
        assert!(
            events.contains(&CommandEvent::AttackItemSpent {
                source: 0,
                item_id: id
            }),
            "{ctx}"
        );
        let mut rest = REST;
        rest[4] = mode != "moving";
        effect(&mut commands, &data, action, times, hits, rest, &ctx);
        outcome(commands.battle(), result, &ctx);
    }
}
