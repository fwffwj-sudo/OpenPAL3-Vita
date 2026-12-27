//! Group 17 waits for its first visual. The seven pearl visuals each
//! contain a single blocking movie task (0x4c2280 / 0x4c24b0).
use std::{collections::VecDeque, io::{Read, Seek, SeekFrom}};

use anyhow::{Context, Result};
use fileformats::pal3::{
    effect::{EffectCatalog, EffectKind, EffectTrack},
    effect_link::EffectStage,
};
use imgui::{TextureId, Ui};
use radiance::{rendering::VideoPlayer, utils::SeekRead, video::VideoStreamState};

use super::{
    effect_instances::{EffectGroupIds, EffectInstancePool, InstanceError},
    effect_playback::CallbackPlayback,
};
use crate::openpal3::{asset_manager::AssetManager, states::global_state::GlobalState};

struct MovieEffect {
    number: u16,
    playback: Option<CallbackPlayback>,
    clock: f32,
}

#[derive(Default)]
pub(super) struct PearlEffects {
    ids: EffectGroupIds,
    pool: Option<EffectInstancePool<MovieEffect>>,
}

impl PearlEffects {
    // 0x4ce340 returns zero on a failed allocation. Group 17 still hits.
    pub(super) fn start(&mut self, assets: Option<&AssetManager>, stage: Option<EffectStage>) -> u32 {
        let Some((assets, stage)) = assets.zip(stage) else { return 0 };
        let group = assets.try_combat_effect_catalog().ok()
            .and_then(|catalog| self.start_effect(&catalog, stage.effect_id));
        if group.is_none() {
            log::warn!("PAL3 pearl visual {} unavailable", stage.effect_id);
        }
        group.unwrap_or(0)
    }

    fn start_effect(&mut self, catalog: &EffectCatalog, effect: i32) -> Option<u32> {
        let [object] = catalog.effect(effect)?.objects.as_slice() else { return None };
        let [track] = object.tracks.as_slice() else { return None };
        let template = catalog.template(object.template_id)?;
        if template.kind != EffectKind::Bink {
            return None;
        }
        self.queue(template.id, track)
    }

    fn queue(&mut self, template: u32, track: &EffectTrack) -> Option<u32> {
        let number = f32::from_bits(track.words[0]);
        // Retail t102 through t108 have zero movie offset (+0x1c).
        if number.fract() != 0. || !(102.0..=108.0).contains(&number)
            || f32::from_bits(track.words[1]) != 0.
        {
            return None;
        }
        let group = self.ids.resolve(0).ok()?;
        let pool = self.pool.get_or_insert_with(|| EffectInstancePool::new(0.).unwrap());
        pool.insert_with(EffectKind::Bink, template, group, |old| {
            let clock = old.map_or(0., |effect| effect.clock);
            let mut playback = CallbackPlayback::new([0.; 3], group, clock)
                .map_err(|_| InstanceError::Initialization)?;
            playback.queue(track).map_err(|_| InstanceError::Initialization)?;
            Ok(MovieEffect { number: number as u16, playback: Some(playback), clock })
        }).ok()?;
        Some(group)
    }

    pub(super) fn active(&self, group: u32) -> bool {
        self.pool.as_ref().is_some_and(|pool| pool.group_active(group))
    }

    pub(super) fn advance_to(&mut self, now: f32) -> Result<VecDeque<u16>> {
        let mut movies = VecDeque::new();
        let Some(pool) = &mut self.pool else { return Ok(movies) };
        if pool.instances().all(|(_, instance)| instance.finished) {
            return Ok(movies);
        }
        pool.advance_to(now, |pool, id, now| {
            let effect = pool.payload_mut(id)?;
            effect.clock = now;
            let playback = effect.playback.as_mut().ok_or(InstanceError::StaleInstance)?;
            playback.advance_with(now, |track, _| {
                    if movies.try_reserve(1).is_ok() {
                        movies.push_back(effect.number);
                    }
                    // MovieLoop blocks the entire scan. Hold the combat frame
                    // until all these callbacks return, then publish on the next scan.
                    track.finish_request();
                })
                .map_err(|_| InstanceError::InvalidClock)?;
            let finished = playback.finished();
            if finished {
                // Same-template reuse needs this slot's last clock, not the movie track.
                effect.playback = None;
            }
            Ok(finished)
        }).map_err(|error| anyhow::anyhow!("Cannot advance pearl effect: {error:?}"))?;
        Ok(movies)
    }
}

/// The video decoder requires both streams. Reject incomplete effect files
/// before handing them to the shared player.
fn movie_reader(assets: &AssetManager, number: u16) -> Result<Box<dyn SeekRead>> {
    let mut reader = assets.try_load_movie_data(&format!("t{number}"))?;
    let mut header = [0u8; 44];
    reader.read_exact(&mut header)?;
    let word = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    anyhow::ensure!(
        header.starts_with(b"BIK") && word(8) > 0 && word(20) > 0 && word(24) > 0
            && word(28) > 0 && word(32) > 0 && word(40) > 0
            && reader.seek(SeekFrom::End(0))? == u64::from(word(4)) + 8,
        "Invalid pearl movie t{number}"
    );
    reader.rewind()?;
    Ok(reader)
}

struct PlayingMovie {
    player: Box<VideoPlayer>,
    size: (u32, u32),
    texture: Option<TextureId>,
}

impl PlayingMovie {
    fn start(state: &GlobalState, number: u16) -> Result<Self> {
        let reader = movie_reader(&state.asset_mgr(), number)?;
        let player = state.play_battle_movie(reader).context("No Bink decoder")?;
        let size = player.get_source_size().context("Missing video size")?;
        anyhow::ensure!(size.0 > 0 && size.1 > 0, "Invalid video size");
        Ok(Self { player, size, texture: None })
    }
}

#[derive(Default)]
pub(super) struct PearlMovies {
    held_delta: Option<f32>,
    queue: VecDeque<u16>,
    playing: Option<PlayingMovie>,
}

impl PearlMovies {
    /// 0x513060 scans effects before combat. A blocking movie resets the
    /// PC clock on return, so the host resumes with the saved delta exactly once.
    pub(super) fn frame_delta(
        &mut self,
        delta: f32,
        scan: impl FnOnce() -> Result<VecDeque<u16>>,
        state: &GlobalState,
        ui: &Ui,
        skip: bool,
    ) -> Result<Option<f32>> {
        if self.held_delta.is_none() {
            self.queue = scan()?;
            if self.queue.is_empty() {
                return Ok(Some(delta));
            }
            self.held_delta = Some(delta);
        }
        if let Some(clip) = self.playing.as_mut() {
            if skip || clip.player.get_state() == VideoStreamState::Stopped {
                clip.player.stop();
                self.playing = None;
                // A skip belongs to this movie only, including on the last clip.
                if skip {
                    return Ok(None);
                }
            }
        }
        while self.playing.is_none() {
            let Some(number) = self.queue.pop_front() else {
                return Ok(self.held_delta.take());
            };
            match PlayingMovie::start(state, number) {
                Ok(clip) => self.playing = Some(clip),
                Err(error) => log::warn!("PAL3 skipped battle movie t{number}: {error:#}"),
            }
        }
        let clip = self.playing.as_mut().unwrap();
        ui.get_background_draw_list()
            .add_rect([0., 0.], ui.io().display_size, [0., 0., 0., 1.])
            .filled(true)
            .build();
        clip.texture = crate::utils::play_movie(ui, &mut clip.player, clip.texture, clip.size, false);
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::casting::{SpellPresentation, SpellPresentationSignals, SpellTiming};
    use std::rc::Rc;

    fn track(number: u16) -> EffectTrack {
        let mut words = [0; 31];
        words[0] = f32::from(number).to_bits();
        words[19] = 1f32.to_bits();
        words[22] = 1;
        EffectTrack { words }
    }

    #[test]
    fn two_movies_block_until_both_callbacks_return_and_the_manager_scans_again() {
        for hz in [30., 60.] {
            let mut fx = PearlEffects::default();
            let a = fx.queue(1, &track(102)).unwrap();
            let b = fx.queue(1, &track(104)).unwrap();
            assert_ne!(a, b);
            for (frame, expected) in [(1, vec![]), (1, vec![]), (2, vec![102, 104]), (2, vec![])] {
                assert_eq!(fx.advance_to(frame as f32 / hz).unwrap(), expected);
                assert!(fx.active(a) && fx.active(b));
            }
            assert!(fx.advance_to(3. / hz).unwrap().is_empty());
            assert!(!fx.active(a) && !fx.active(b));
            let c = fx.queue(1, &track(103)).unwrap();
            assert!(fx.active(c) && !fx.active(a));
            assert!(fx.advance_to(3. / hz).unwrap().is_empty());
            assert!(fx.advance_to(4. / hz).unwrap().is_empty());
            assert_eq!(fx.advance_to(5. / hz).unwrap(), [103]);
            assert!(fx.advance_to(6. / hz).unwrap().is_empty());
            assert!(!fx.active(c));
        }
    }

    #[test]
    fn live_visual_holds_the_hit_once_and_rechecks_the_source_on_release() {
        for (created, alive) in [(false, true), (true, true), (true, false)] {
            let mut fx = PearlEffects::default();
            let mut cast = SpellPresentation::new(SpellTiming {
                first_visual: 0., second_visual: 0., effect: 0.,
            });
            let mut group = None;
            let mut hits = 0;
            for frame in 0..=4 {
                let now = frame as f32 / 60.;
                let movies = fx.advance_to(now).unwrap();
                assert_eq!(movies.len(), usize::from(created && frame == 2));
                let signals = SpellPresentationSignals {
                    group_valid: true, actor_idle: frame != 3, affordable: true,
                    aborted: false, actor_enabled: frame < 2 || alive,
                };
                let step = cast.advance_with_visual(now, signals, |start| {
                    if start {
                        assert!(group.is_none());
                        group = Some(if created {
                            fx.queue(1, &track(103)).unwrap()
                        } else {
                            fx.start(None, None)
                        });
                    }
                    fx.active(group.unwrap())
                });
                if let Some(step) = step {
                    assert_eq!(step.first_visual, frame == 0);
                    if step.apply_effect {
                        assert_eq!(frame, if created { 3 } else { 0 });
                        hits += 1;
                    }
                }
            }
            assert_eq!(hits, usize::from(alive));
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; original effect graph, links and Bink files"]
    fn shipped_pearl_clips_follow_the_authored_track_and_have_audio_and_video() {
        let assets = AssetManager::new(
            Rc::new(crate::openpal3::scene::mechanism_tests::UnusedFactory),
            Rc::new(packfs::init_virtual_fs(std::env::var("PAL3_ASSET_PATH").unwrap(), None)),
        );
        let links = assets.combat_effect_links();
        let mut fx = PearlEffects::default();
        for (item, effect, clip, frames) in [
            (6119, 552, 102, 170), (6120, 554, 104, 130), (6121, 553, 103, 170),
            (6122, 555, 105, 160), (6123, 558, 106, 161), (6124, 556, 107, 130),
            (6125, 557, 108, 151),
        ] {
            let link = links.get(item).unwrap();
            assert_eq!(link.stages[0].effect_id, effect);
            assert_eq!((link.stages[0].start_time, link.effect_time), (0., 0.));
            let group = fx.start(Some(&assets), Some(link.stages[0]));
            assert_ne!(group, 0, "missing effect for item {item}");
            let base = 12. + (item - 6119) as f32;
            assert!(fx.advance_to(base).unwrap().is_empty());
            assert_eq!(fx.advance_to(base + 0.033).unwrap(), [clip]);
            assert!(fx.active(group));
            assert!(fx.advance_to(base + 0.067).unwrap().is_empty());
            assert!(!fx.active(group));
            let mut file = movie_reader(&assets, clip).unwrap();
            let mut header = [0u8; 44];
            file.read_exact(&mut header).unwrap();
            let word = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
            assert_eq!([word(8), word(20), word(24), word(28), word(32), word(40)],
                       [frames, 800, 600, 30, 1, 1]);
        }
    }
}
