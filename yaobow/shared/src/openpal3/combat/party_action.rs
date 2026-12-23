//! 0x4c0740 and 0x4c0c10. The Action object owns the model separately
//! from the command queue. The last live track decides which slot is freed.
use super::{CallbackPlayback, EffectObject, PlaybackError};
use std::{cell::Cell, rc::Rc};

type Point = [f32; 3];
type Origin = Rc<Cell<Option<Point>>>;

pub(in crate::openpal3::combat) enum ActorTrack {
    Step {
        slot: usize,
        clip: Option<u32>,
        position: Point,
        interpolate: Option<(Origin, f32)>,
        face_travel: bool,
        end_yaw: Option<f32>,
        alpha_step: f32,
    },
    Release(usize),
}

pub(super) struct ActionClock {
    playback: CallbackPlayback,
    // Each native phase stores its own captured start (+2c/+30/+34).
    origins: [Option<Origin>; 8],
    actor: Option<usize>,
}

impl ActionClock {
    #[cfg(test)]
    pub(super) fn finished(&self) -> bool {
        self.playback.finished()
    }

    pub(super) fn new(object: &EffectObject, group: u32, now: f32) -> Result<Self, PlaybackError> {
        let mut playback = CallbackPlayback::new([0.; 3], group, now)?;
        let mut origins = std::array::from_fn(|_| None);
        for track in &object.tracks {
            let word = |i: usize| f32::from_bits(track.words[i]);
            let actor = word(21).round_ties_even();
            if !(0.0..11.0).contains(&actor) || !word(23).is_finite() {
                return Err(PlaybackError::InvalidParameters);
            }
            let index = playback.queue(track)?;
            if word(17) > 0. {
                origins[index] = Some(Rc::new(Cell::new(None)));
            }
        }
        Ok(Self {
            playback,
            origins,
            actor: None,
        })
    }

    pub(super) fn advance(
        &mut self,
        now: f32,
        dt: f32,
        previous_over: u16,
        out: Option<&mut Vec<ActorTrack>>,
    ) -> Result<bool, PlaybackError> {
        let Some(out) = out else {
            self.playback.advance_with(now, |_, _| {})?;
            return Ok(self.playback.finished());
        };
        self.playback.advance_with(now, |track, at| {
            let words = &track.track.words;
            let value = |index: usize| f32::from_bits(words[index]);
            let slot = value(21).round_ties_even() as usize;
            self.actor = Some(slot);
            let start = !track.consumed[0];
            // +72 allows the last gbActor OVER to end this phase, even
            // when its nominal duration has not elapsed (4304, 7705).
            let ended = words[22] & 0x00ff_0000 != 0 && previous_over & (1 << slot) != 0;
            track.consumed[0] = true;
            let elapsed = f64::from(at) - f64::from(track.starts[2]);
            let duration = f64::from(value(19));
            // The first velocity step uses this entire scan. Clip only the
            // overshoot on the last scan, as at 0x4c0cc0.
            let step = f64::from(dt) - (elapsed - duration).max(0.);
            let origin = self.origins[track.slot].clone();
            let position = if origin.is_some() {
                std::array::from_fn(|i| value(10 + i))
            } else {
                std::array::from_fn(|i| (f64::from(value(1 + i)) * step) as f32)
            };
            let factor = if elapsed >= duration {
                1.
            } else {
                (elapsed / duration) as f32
            };
            let clip = value(0).round_ties_even() as u32;
            out.push(ActorTrack::Step {
                slot,
                clip: (start && clip > 0).then_some(clip),
                position,
                interpolate: origin.map(|point| (point, factor)),
                face_travel: words[22] & 0xff00 != 0,
                end_yaw: ((ended || elapsed >= duration) && value(23) > 0.).then_some(value(23)),
                alpha_step: (f64::from(value(14)) * step) as f32,
            });
            if ended {
                track.finish_request();
            }
        })?;
        if self.playback.finished()
            && let Some(actor) = self.actor.take()
        {
            out.push(ActorTrack::Release(actor));
        }
        Ok(self.playback.finished())
    }
}
