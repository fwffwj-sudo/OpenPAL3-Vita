//! 0x513060 updates the ordinary and unscaled effect managers in that order.
//! The renderer is optional. A timing-only graph still dispatches child effects,
//! sound cues and the time tracks which affect other action groups.
use super::{
    audio_playback::AudioCue,
    casting::SpellPresentationStep,
    commands::CastKind,
    effect_instances::EffectGroupIds,
    effect_world::{EffectPlan, EffectWorld, EffectWorldError},
};
use fileformats::pal3::{effect::EffectCatalog, effect_link::EffectStage};
use std::rc::Rc;

pub(super) struct CastEffects {
    ids: EffectGroupIds,
    normal: Option<EffectWorld>,
    unscaled: Option<EffectWorld>,
    raw: f64,
    now: f32,
    scale: f32,
    pub(super) previous_over: u16,
    #[cfg(test)]
    pub(super) timing_only_actions: bool,
}

impl CastEffects {
    pub(super) fn new(now: f32) -> Self {
        Self {
            ids: EffectGroupIds::default(),
            normal: None,
            unscaled: None,
            now,
            raw: now.into(),
            scale: 1.,
            previous_over: 0,
            #[cfg(test)]
            timing_only_actions: false,
        }
    }

    #[cfg(test)]
    pub(super) fn has_audio(&self) -> bool {
        [&self.normal, &self.unscaled]
            .into_iter()
            .flatten()
            .any(EffectWorld::has_audio)
    }

    #[cfg(test)]
    pub(super) fn set_world_scale_for_test(&mut self, scale: f32) {
        self.scale = scale;
    }

    pub(super) fn scale(&self) -> f32 {
        self.scale
    }

    pub(super) fn actor_tracks(&self) -> impl Iterator<Item = &super::effect_world::ActorTrack> {
        self.normal
            .iter()
            .chain(&self.unscaled)
            .flat_map(EffectWorld::actor_tracks)
    }

    pub(super) fn scaled_delta(&self, seconds: f64) -> f64 {
        seconds * f64::from(self.scale)
    }

    fn start(
        &mut self,
        catalog: Option<&Rc<EffectCatalog>>,
        stage: Option<EffectStage>,
        kind: CastKind,
    ) -> u32 {
        let Some((catalog, stage)) = catalog.zip(stage) else {
            return 0;
        };
        self.start_at(catalog, stage.effect_id, stage.position, Some(kind))
    }

    pub(super) fn start_at(
        &mut self,
        catalog: &Rc<EffectCatalog>,
        root: i32,
        origin: [f32; 3],
        kind: Option<CastKind>,
    ) -> u32 {
        let result = EffectPlan::prepare_clocks(catalog, root).and_then(|mut plan| {
            // Includes five party skills and eight boss actions. Slot
            // numbers come from the tracks, independently of the caster.
            plan.drive_actors = matches!(
                kind,
                Some(CastKind::Combined | CastKind::Skill | CastKind::Magic)
            );
            #[cfg(test)]
            if self.timing_only_actions {
                plan.drive_actors = false;
            }
            let (world, now) = if kind == Some(CastKind::Sword) {
                (&mut self.unscaled, self.raw as f32)
            } else {
                (&mut self.normal, self.now)
            };
            if world.is_none() {
                *world = Some(EffectWorld::new(now)?);
            }
            world
                .as_mut()
                .unwrap()
                .start(&mut self.ids, Rc::new(plan), origin)
        });
        result.unwrap_or_else(|e| {
            // Native 0x4ce340 returns zero on failed admission. A caller
            // polling that handle must be able to finish in the same scan.
            log::warn!("PAL3 cast effect {root} unavailable: {e:?}");
            0
        })
    }

    fn active(&self, group: u32) -> bool {
        group != 0
            && [&self.normal, &self.unscaled]
                .into_iter()
                .flatten()
                .any(|w| w.group_active(group) == Ok(true))
    }

    pub(super) fn advance_to(
        &mut self,
        now: f32,
        raw_delta: f64,
    ) -> Result<Vec<AudioCue>, EffectWorldError> {
        self.raw += raw_delta;
        self.now = now;
        let raw = self.raw as f32;
        let mut cues = Vec::new();
        for (world, clock) in [(&mut self.normal, now), (&mut self.unscaled, raw)] {
            if let Some(world) = world {
                let next = world.advance_cast(
                    clock,
                    raw,
                    raw_delta as f32,
                    &mut self.scale,
                    self.previous_over,
                )?;
                super::audio_playback::append_cues(&mut cues, next);
            }
        }
        Ok(cues)
    }
}

/// The live manager outlasts any one central actor group. A sword's second
/// visual in particular can finish after the next order has started.
#[derive(Default)]
pub(super) struct CastVisuals {
    handles: [Option<u32>; 2],
    pub(super) ended: bool,
}

impl CastVisuals {
    // 0x4fff60 locks +6c while polling the FIRST unscaled handle only.
    pub(super) fn sword_wait(
        &mut self,
        start: bool,
        effects: &mut CastEffects,
        catalog: Option<&Rc<EffectCatalog>>,
        stage: Option<EffectStage>,
    ) -> bool {
        if start {
            self.handles[0] = Some(effects.start(catalog, stage, CastKind::Sword));
            effects.scale = 0.;
        }
        self.handles[0].is_none_or(|id| effects.active(id))
    }

    pub(super) fn consume(
        &mut self,
        kind: CastKind,
        step: &SpellPresentationStep,
        effects: &mut CastEffects,
        catalog: Option<&Rc<EffectCatalog>>,
        stages: [Option<EffectStage>; 2],
    ) {
        let sword = kind == CastKind::Sword;
        for (i, requested) in [step.first_visual, step.second_visual]
            .into_iter()
            .enumerate()
        {
            if requested && self.handles[i].is_none() && stages[i].is_some() {
                self.handles[i] = Some(effects.start(catalog, stages[i], kind));
            }
        }
        self.ended = step.ended || (sword && step.apply_effect);
        if sword && self.ended {
            self.release_sword(effects);
        }
    }

    pub(super) fn sword_active(&self) -> bool {
        self.handles[0].is_some() && !self.ended
    }

    pub(super) fn release_sword(&self, effects: &mut CastEffects) {
        if self.handles[0].is_some() {
            effects.scale = 1.;
        }
    }

    // 0x4ff5c0 hits at the link timestamp but retains the group until both
    // handles have retired and the source is idle.
    pub(super) fn finished(&self, kind: CastKind, effects: &CastEffects) -> bool {
        self.ended
            && (kind != CastKind::Combined
                || self.handles.iter().flatten().all(|id| !effects.active(*id)))
    }
}
