//! Replay field HP through the same MV3 models that ActiveTrial installs.
//! Intro pause is released at F4 only to reproduce the controlled PC input.
use super::*;
use crate::openpal3::combat::lifecycle::BattleSettings;

type Status = (i32, [u8; 8], u32, [i32; 6], Vec<u32>);
type Entry = (usize, i32, bool, Vec<u32>, Status, Vec<(Status, f32)>);

#[test]
#[ignore = "requires PAL3_PARTY_ENTRY_ORACLE and PAL3_ASSET_PATH"]
fn native_party_entry_model_and_meter_match_initial_and_resumed_frames() {
    let assets = assets();
    let bytes = std::fs::read(std::env::var("PAL3_PARTY_ENTRY_ORACLE").unwrap()).unwrap();
    let cases: Vec<Entry> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(cases.len(), 80);
    for (slot, hp, immune, _, initial, frames) in cases {
        let mut formation = [None; ACTOR_SLOTS];
        formation[..5].copy_from_slice(&[Some(1), Some(2), Some(3), Some(4), Some(5)]);
        formation[10] = Some(6);
        let mut host = entry_host(&assets, formation, Opening::Normal, |actors| {
            for (i, actor) in actors[..5].iter_mut().enumerate() {
                let actor = actor.as_mut().unwrap();
                actor.weapon_subtype = [0, 6, 5, 3, 2][i];
                actor.attributes.speed = 8;
                actor.vitals.current.hp = if i == slot { hp } else { 5000 };
                actor.poison_immune = i == slot && immune;
            }
        });
        let entity = host.arena.actor(slot).unwrap();
        let controller = RoleController::get_role_controller(entity.clone()).unwrap();
        let role = controller.inner::<RoleController>();
        let actor = host.commands.battle().actor(slot).unwrap();
        assert_eq!(actor.vitals.current.hp, initial.0);
        assert!(actor.vitals.enabled);
        assert_eq!(role.active_animation_name(), "z04");
        let mut terminal = BattleTerminal::new(BattleSettings::default());
        let magic = MagicState::default();
        let mut ticks = 0;
        let mut clip = "z04";
        assert_eq!(frames.len(), 6);
        for (index, (expected, rate)) in frames.into_iter().enumerate() {
            let ctx = format!("slot {slot} hp {hp} immune {immune} F{}", index + 1);
            if index == 3 {
                host.entry_finished = true;
                host.commands.set_running(true);
                host.commands.set_active(true);
            }
            let step = host.advance_trial(1. / 60., &mut terminal, &magic).unwrap();
            host.update_models_precise(1. / 60.);
            assert!(host.blocked().is_none(), "{ctx} {:?}", host.blocked());
            let battle = host.commands.battle();
            let actor = battle.actor(slot).unwrap();
            let meter = battle.timeline().meter(slot).unwrap();
            assert_eq!(actor.vitals.current.hp, expected.0, "{ctx}");
            assert_eq!(actor.vitals.enabled, expected.1[1] != 0, "{ctx}");
            assert_eq!(
                battle.feedback.model_enabled(slot),
                expected.1[7] != 0,
                "{ctx}"
            );
            assert_eq!(step.disabled[slot], index == 0 && hp <= 0, "{ctx}");
            assert!(entity.visible() && role.is_active(), "{ctx}");
            assert_eq!(
                [
                    meter.ready,
                    meter.action,
                    meter.ready_crossings,
                    meter.ready_rate as i32,
                    meter.action_rate as i32,
                    meter.preparing as i32
                ],
                expected.3,
                "{ctx}"
            );
            let next = match expected.2 {
                32 => "z04",
                46 => "z17",
                47 => "z18",
                _ => unreachable!(),
            };
            assert_eq!(role.active_animation_name(), next, "{ctx}");
            if next != clip {
                ticks = 0;
                clip = next;
            }
            ticks += (f64::from(rate) * (1.0 / 60.) * 4800.) as u32;
            assert_eq!(host.actor_clock.ticks(slot), ticks, "{ctx}");
        }
    }
}
