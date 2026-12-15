"""Compare current Rust functions with fixed PAL3 PC observations. See docs/PAL3_BATTLE_EFFECTS.md."""

import argparse
import os
from pathlib import Path
import subprocess
import tempfile

REPO = Path(__file__).resolve().parents[1]
COMBAT = REPO / "yaobow/shared/src/openpal3/combat"


def extract(name, start, end, *, include_derive=False):
    source = (COMBAT / name).read_text(encoding="utf-8")
    try:
        offset = source.index(start)
        stop = source.index(end, offset)
        if end.startswith("fn "):
            stop = source.index("\n}", stop) + 2
        if include_derive:
            offset = source.rindex("#[derive(", 0, offset)
        return source[offset:stop]
    except ValueError as exc:
        raise RuntimeError(f"Check {name} after a source change. Expected {start!r} through {end!r}") from exc


# Compile the production functions inside a small module so pub(super) stays intact.
# Tests supply formation elements directly, without the arena or actor model.
PROBE = """
#![allow(dead_code)]
mod combat {
    use std::process::ExitCode;
    SOURCE

    pub(super) fn run(strict: bool) -> ExitCode {
        let mut count = 0;
        let mut diffs = 0;
        let mut compare = |name: &str, pc: (i32, u32, u32), vita: (i32, u32, u32)| {
            count += 1;
            let mark = if vita == pc { "ok" } else { diffs += 1; "DIFF" };
            println!("{name:<24} {mark:<5} PC {pc:?}  Rust {vita:?}");
        };
        println!("Damage (delta, RNG state, draws)");
        // Name, level, base amount, element index (5 = neutral), seed, measured PC result.
        for (name, level, amount, element, seed, pc) in [
            ("301 L1 element 1", 1, -25, 0, 1, (-24, 3357800067, 2)),
            ("301 L4 neutral", 4, -25, 5, 1, (-28, 3357800067, 2)),
            ("301 L4 matched", 4, -25, 2, 1, (-42, 3357800067, 2)),
            ("301 L4 opposed", 4, -25, 3, 1, (-14, 3357800067, 2)),
            ("305 L41 matched", 41, -120, 2, 12345, (-603, 1255958651, 2)),
            ("synthetic L4", 4, -5, 0, 1, (-6, 3357800067, 2)),
        ] {
            let mut rng = CombatRng::new(seed);
            let pos = (element < 5).then_some(element);
            let delta = party_spell_delta(level, amount, [false, false, true, false, false], pos, &mut rng);
            compare(name, pc, (delta, rng.state(), rng.draws()));
        }
        for (name, amount, expected) in [("201 L4 enemy", -25, -7), ("211 L4 enemy", -175, -51)] {
            let mut rng = CombatRng::new(1);
            let delta = enemy_spell_delta(4, amount, &mut rng);
            compare(name, (expected, 3357800067, 2), (delta, rng.state(), rng.draws()));
        }
        println!("Presentation (effect sample bitmask, count, ended at sample)");
        // Shared presentation only. This skips the boss admission check and the AI.
        for (name, initial, at_effect, pc) in [
            ("7709 full", 500, 500, (2, 1, 3)),
            ("7709 below cost", 79, 79, (0, 0, 1)),
            ("7709 exact cost", 80, 80, (2, 1, 3)),
            ("7709 late drain", 500, 79, (2, 1, 3)),
        ] {
            let mut cast = SpellPresentation::new(SpellTiming {
                first_visual: 0.0, second_visual: 0.0, effect: 4.0,
            });
            let mut result = (0, 0, 0);
            for (i, t) in [3.999, 4.0, 4.001].into_iter().enumerate() {
                let mp = if i == 0 { initial } else { at_effect };
                let step = cast.advance(t, SpellPresentationSignals {
                    group_valid: true, actor_idle: i != 1, actor_enabled: true,
                    affordable: mp >= 80, aborted: false,
                }).expect("increasing test timestamps");
                if step.apply_effect {
                    result.0 |= 1 << i;
                    result.1 += 1;
                }
                if step.ended {
                    result.2 = i as u32 + 1;
                    break;
                }
            }
            compare(name, pc, result);
        }
        println!("{diffs} differences in {count} cases");
        if strict && diffs > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS }
    }
}
fn main() -> std::process::ExitCode {
    combat::run(std::env::args().any(|a| a == "--strict"))
}
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--strict", action="store_true", help="Return 1 if any comparison differs")
    parser.add_argument("--rustc", default=os.environ.get("RUSTC", "rustc"))
    args = parser.parse_args()
    source = "\n".join([
        extract("mod.rs", "pub struct CombatRng", "fn native_integer("),
        extract("magic.rs", "pub fn enemy_spell_delta", "#[cfg(test)]"),
        extract("casting.rs", "pub struct SpellTiming", "#[cfg(test)]", include_derive=True),
    ])
    with tempfile.TemporaryDirectory(prefix="pal3-spell-") as directory:
        folder = Path(directory)
        exe = folder / ("probe.exe" if os.name == "nt" else "probe")
        (folder / "probe.rs").write_text(PROBE.replace("SOURCE", source), encoding="utf-8")
        subprocess.run([args.rustc, "--edition=2024", folder / "probe.rs", "-o", exe], check=True)
        return subprocess.run([exe] + (["--strict"] if args.strict else [])).returncode


if __name__ == "__main__":
    raise SystemExit(main())
