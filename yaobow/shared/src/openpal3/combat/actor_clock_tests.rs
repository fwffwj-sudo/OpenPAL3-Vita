//! 0x100032e0 updates sampled against the original action lengths and key tables.
//! The trace captures posted messages, before the actor's seven-entry ring.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Clip {
    length: u32,
    keys: Vec<(u32, String)>,
}

#[derive(Deserialize)]
struct Scenario {
    steps: Vec<[u32; 2]>,
}

#[derive(Deserialize)]
struct Missing {
    case: usize,
    rate: u32,
    request: String,
}

#[derive(Deserialize)]
struct Case {
    clip: usize,
    #[serde(default)]
    looping: bool,
    #[serde(default)]
    age: u32,
    scenario: Option<usize>,
    hz: Option<u32>,
    wide: Option<bool>,
    rate: Option<u32>,
    ticks: Vec<u32>,
    posts: Vec<Vec<u32>>,
}

#[derive(Deserialize)]
struct Trace {
    tokens: std::collections::HashMap<String, u32>,
    clips: Vec<Clip>,
    cases: Vec<Case>,
    scenarios: Vec<Scenario>,
    missing: Vec<Missing>,
    precision: Vec<Case>,
    boundaries: Vec<Case>,
}

#[test]
#[ignore = "requires PAL3_ENEMY_ORACLE from pal3_enemy_actor_clock.py"]
fn native_actor_clock_matches_posts_wraps_and_final_frame_suppression() {
    let root = std::path::PathBuf::from(std::env::var("PAL3_ENEMY_ORACLE").unwrap());
    let d: Trace =
        serde_json::from_slice(&std::fs::read(root.join("actor_clock.json")).unwrap()).unwrap();
    assert_eq!(
        (d.clips.len(), d.cases.len(), d.missing.len()),
        (1157, 4781, 420)
    );
    assert_eq!((d.precision.len(), d.boundaries.len()), (40, 288));
    for (name, &token) in &d.tokens {
        let expected = matches!(name.as_str(), "work" | "work1").then_some(token as i32);
        assert_eq!(AttackMarkers::event_id(name), expected, "{name}");
    }
    for row in &d.missing {
        assert_eq!(row.rate, base_rate(&row.request).to_bits());
        assert!(d.cases[row.case].scenario.is_some());
    }
    let mut count = 0;
    for (index, case) in d
        .cases
        .iter()
        .chain(&d.precision)
        .chain(&d.boundaries)
        .enumerate()
    {
        let clip = &d.clips[case.clip];
        let keys: Vec<_> = clip
            .keys
            .iter()
            .map(|(t, name)| AnimationEvent::new(name.clone(), *t as f32 / KEY_UNITS))
            .collect();
        let mut track = Track {
            playback: Some((1, 1)),
            ticks: case.age,
            length: clip.length,
        };
        let mut posts = Vec::new();
        for (frame, &ticks) in case.ticks.iter().enumerate() {
            let (dt, rate) = if let Some(scenario) = case.scenario {
                let steps = &d.scenarios[scenario].steps;
                let [raw, rate] = steps[frame % steps.len()].map(f32::from_bits);
                (f64::from(raw), rate)
            } else {
                let dt = 1. / f64::from(case.hz.unwrap());
                let raw = if case.wide.unwrap() {
                    dt
                } else {
                    f64::from(dt as f32)
                };
                (raw, f32::from_bits(case.rate.unwrap()))
            };
            let span = track.advance((1, 1), rate, dt, clip.length, case.looping);
            assert_eq!(track.ticks, ticks, "case {index} F{}", frame + 1);
            let mut messages = Vec::new();
            span.post(&keys, |key| {
                if messages.is_empty() {
                    messages.push((frame + 1) as u32);
                }
                messages.push(d.tokens[&key.name]);
            });
            if !messages.is_empty() {
                posts.push(messages);
            }
            count += 1;
        }
        assert_eq!(posts, case.posts, "case {index} clip {}", case.clip);
    }
    assert_eq!(count, 244998);
}

#[test]
fn ending_crossing_drops_work_for_single_play_and_posts_over_first_for_loop() {
    let keys = [
        AnimationEvent::new("work1".into(), 2. / KEY_UNITS),
        AnimationEvent::new("work".into(), 15. / KEY_UNITS),
    ];
    for (looping, expected) in [(false, vec!["over"]), (true, vec!["over", "work", "work1"])] {
        let span = TickRange {
            start: 11,
            end: 18,
            length: 16,
            looping,
        };
        let mut messages = Vec::new();
        span.post(&keys, |key| messages.push(key.name.clone()));
        assert_eq!(messages, expected);
    }
}
