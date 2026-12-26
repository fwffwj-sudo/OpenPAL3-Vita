use super::*;
use serde::Deserialize;

fn meter(speed: i32) -> InitiativeTimeline {
    let mut line = InitiativeTimeline::new(
        std::array::from_fn(|i| (i == 10).then_some(speed)),
        Opening::PartyReady,
        &mut CombatRng::new(1),
    );
    line.enable_patch_precision();
    line.set_running(true);
    line
}

#[test]
fn cube_ready_and_charge_use_separate_fractions_and_no_phantom_time() {
    let mut line = meter(3);
    for f in 1..=60 {
        line.advance_to((f as f64 / 60.) as f32, [true; ACTOR_SLOTS]);
    }
    assert_eq!(line.meter(10).unwrap().ready, 1750);
    line.begin_action(10, 70);
    for f in 1..=60 {
        line.advance_to((1. + f as f64 / 60.) as f32, [true; ACTOR_SLOTS]);
    }
    assert_eq!(line.meter(10).unwrap().action, 3500);
    line.cancel_action(10);
    line.advance_to(2.125, [true; ACTOR_SLOTS]);
    line.set_paused(true);
    line.advance_to(3., [true; ACTOR_SLOTS]);
    line.set_paused(false);
    line.hold_actor(10, true);
    line.advance_to(4., [true; ACTOR_SLOTS]);
    line.hold_actor(10, false);
    line.advance_to(5., [false; ACTOR_SLOTS]);
    line.advance_to(5.125, [true; ACTOR_SLOTS]);
    assert_eq!(line.meter(10).unwrap().ready, 5750 + 437);
}

#[test]
fn same_integer_writes_preserve_the_fraction_and_different_writes_resync() {
    let mut line = meter(5);
    line.advance_to(0.125, [true; ACTOR_SLOTS]);
    assert_eq!(line.meter(10).unwrap().ready, 281);
    line.set_progress(10, 281, 0, false);
    line.advance_to(0.25, [true; ACTOR_SLOTS]);
    assert_eq!(line.fractional.unwrap()[10][0].precise, 562.5);
    line.set_progress(10, 1, 0, false);
    line.advance_to(0.375, [true; ACTOR_SLOTS]);
    assert_eq!(line.fractional.unwrap()[10][0].precise, 282.25);
    line.set_progress(10, 11500, 0, false);
    line.advance_to(0.3751, [true; ACTOR_SLOTS]);
    assert_eq!(line.fractional.unwrap()[10][0].precise, 11500.);
    line.set_progress(10, 0, 11500, true);
    line.advance_to(0.3752, [true; ACTOR_SLOTS]);
    assert!(line.fractional.unwrap()[10][1].precise > 11500.);
    line.advance_to(0.5, [true; ACTOR_SLOTS]);
    assert_eq!(line.fractional.unwrap()[10][1].precise, 11500.);
}

#[derive(Deserialize)]
struct Samples {
    cases: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    name: String,
    hz: u32,
    scale: u32,
    frames: Vec<Frame>,
}
#[derive(Deserialize)]
struct Frame {
    time: f32,
    edit: Edit,
    meter: [i32; 8],
    whole: [i32; 2],
    bits: [u64; 2],
}
#[derive(Deserialize)]
struct Edit {
    progress: Option<[i32; 3]>,
    speed: Option<i32>,
    begin: Option<u8>,
    cancel: Option<bool>,
    paused: Option<bool>,
    held: Option<bool>,
    enabled: Option<bool>,
    replace: Option<i32>,
}

#[test]
#[ignore = "Requires pal3_enemy_timing.py --meters-only with the installed PC files"]
fn native_enemy_meter_and_both_patch_mirrors_match_each_pc_frame() {
    let bytes = std::fs::read(
        std::path::PathBuf::from(std::env::var_os("PAL3_ENEMY_ORACLE").unwrap()).join("meter.json"),
    )
    .unwrap();
    let samples: Samples = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(samples.cases.len(), 16);
    let mut frames = 0;
    for case in samples.cases {
        let mut line = meter(5);
        let mut enabled = [true; ACTOR_SLOTS];
        let mut time = 0.0_f64;
        for (index, frame) in case.frames.into_iter().enumerate() {
            let e = frame.edit;
            if let Some([ready, action, preparing]) = e.progress {
                line.set_progress(10, ready, action, preparing != 0);
            }
            if let Some(speed) = e.speed {
                line.set_speed(10, speed);
            }
            if let Some(rate) = e.begin {
                line.begin_action(10, rate);
            }
            if e.cancel == Some(true) {
                line.cancel_action(10);
            }
            if let Some(value) = e.paused {
                line.set_paused(value);
            }
            if let Some(value) = e.held {
                line.hold_actor(10, value);
            }
            if let Some(value) = e.enabled {
                enabled[10] = value;
            }
            if let Some(speed) = e.replace {
                line.replace_actor(10, speed);
                enabled[10] = true;
            }
            time += f64::from(case.scale) / f64::from(case.hz);
            let context = format!(
                "{} {}Hz x{} frame {}",
                case.name,
                case.hz,
                case.scale,
                index + 1
            );
            assert_eq!(time as f32, frame.time, "{context}");
            assert!(line.advance_to(frame.time, enabled));
            let m = line.meter(10).unwrap();
            assert_eq!(
                [
                    m.ready,
                    m.action,
                    m.ready_crossings,
                    m.ready_rate as i32,
                    m.action_rate as i32,
                    m.preparing as i32,
                    m.held as i32,
                    1
                ],
                frame.meter,
                "{context}"
            );
            let acc = line.fractional.as_ref().unwrap()[10];
            assert_eq!(acc.map(|a| a.whole), frame.whole, "{context}");
            assert_eq!(acc.map(|a| a.precise.to_bits()), frame.bits, "{context}");
            frames += 1;
        }
    }
    assert_eq!(frames, 2160);
}
