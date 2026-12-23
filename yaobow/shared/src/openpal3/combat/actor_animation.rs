use crosscom::ComRc;
use radiance::{
    comdef::IAnimatedMeshComponent,
    components::mesh::{AnimatedMeshComponent, MorphAnimationState, event::AnimationEvent},
};

use crate::openpal3::{
    comdef::IRoleController,
    scene::{RoleAnimationRepeatMode, RoleController},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorAnimationError {
    Inactive,
    AutomaticIdle,
    MissingAnimation,
    Invalidated,
}

pub struct ActorAnimationStep {
    pub events: Vec<AnimationEvent>,
    pub finished: bool,
}

/// gbActor's eight-position ring leaves one entry unused. 0x509afc
/// retrieves at most one message during each actor scan, even when a
/// single model update crossed more than one action key.
#[derive(Default)]
pub(crate) struct BattlePlayback {
    key: (u64, u64),
    pub(super) driven: bool,
    pending: std::collections::VecDeque<AnimationEvent>,
    current: Option<AnimationEvent>,
    requested: Option<&'static str>,
}

impl BattlePlayback {
    pub(super) fn bind(role: &RoleController) -> std::cell::RefMut<'_, Self> {
        let key = (
            role.playback_id(),
            role.active_animation()
                .inner::<AnimatedMeshComponent>()
                .playback_id(),
        );
        std::cell::RefMut::map(role.battle_playback.borrow_mut(), |entry| {
            let state = entry.get_or_insert_with(Default::default);
            if state.key != key {
                state.key = key;
                state.requested = None;
                state.pending.clear();
                state.current = None;
            }
            &mut **state
        })
    }

    pub(super) fn driven(role: &RoleController) -> bool {
        role.battle_playback
            .borrow()
            .as_ref()
            .is_some_and(|s| s.driven)
    }

    pub(super) fn scan(&mut self) -> bool {
        self.current = self.pending.pop_front();
        self.current
            .as_ref()
            .is_some_and(|event| event.name == "over")
    }

    pub(super) fn post(&mut self, event: &AnimationEvent) {
        if self.pending.len() < 7 {
            self.pending.push_back(event.clone());
        }
    }

    pub(super) fn requested(role: &RoleController) -> Option<&'static str> {
        if role.battle_playback.borrow().is_none() {
            return None;
        }
        Self::bind(role).requested
    }

    /// A failed GotoAction changes the requested motion at +19a8 while
    /// preserving the previous playback cursor and unread messages.
    pub(super) fn record_failed(role: &RoleController, name: &'static str) {
        if role.battle_playback.borrow().is_some() {
            Self::bind(role).requested = Some(name);
        }
    }
}

pub struct ActorAnimation {
    controller: ComRc<IRoleController>,
    mesh: ComRc<IAnimatedMeshComponent>,
    name: String,
    playback_id: u64,
    role_playback_id: u64,
}

impl ActorAnimation {
    pub fn start(
        controller: ComRc<IRoleController>,
        name: &str,
    ) -> Result<Self, ActorAnimationError> {
        Self::start_with_mode(controller, name, RoleAnimationRepeatMode::Repeat(1))
    }

    pub fn start_loop(
        controller: ComRc<IRoleController>,
        name: &str,
    ) -> Result<Self, ActorAnimationError> {
        Self::start_with_mode(controller, name, RoleAnimationRepeatMode::Loop)
    }

    fn start_with_mode(
        controller: ComRc<IRoleController>,
        name: &str,
        mode: RoleAnimationRepeatMode,
    ) -> Result<Self, ActorAnimationError> {
        let role = controller.inner::<RoleController>();
        if !role.is_active() {
            return Err(ActorAnimationError::Inactive);
        }
        // The battle host owns return/death/casting transitions, not the
        // adventure controller's automatic return to its idle clip.
        if role.auto_play_idle() {
            return Err(ActorAnimationError::AutomaticIdle);
        }
        if !role.try_play_anim(name, mode) {
            return Err(ActorAnimationError::MissingAnimation);
        }
        Self::capture_current(controller)
    }

    pub(super) fn capture_current(
        controller: ComRc<IRoleController>,
    ) -> Result<Self, ActorAnimationError> {
        let role = controller.inner::<RoleController>();
        if !role.is_active() {
            return Err(ActorAnimationError::Inactive);
        }
        if role.auto_play_idle() {
            return Err(ActorAnimationError::AutomaticIdle);
        }
        let mesh = role.active_animation();
        let component = mesh.inner::<AnimatedMeshComponent>();
        component.set_capture_animation_events(!BattlePlayback::driven(role));
        let playback_id = component.playback_id();
        let name = role.active_animation_name();
        let role_playback_id = role.playback_id();
        Ok(Self {
            controller,
            mesh,
            name,
            playback_id,
            role_playback_id,
        })
    }

    /// A successful 0x4c0c10 GotoAction replaces the model clip without
    /// changing the current task. Its next poll uses the new model stream.
    pub(super) fn adopt_effect_clip(&mut self) -> anyhow::Result<()> {
        *self = Self::capture_current(self.controller.clone())
            .map_err(|e| anyhow::anyhow!("Cannot follow an authored action: {e:?}"))?;
        Ok(())
    }

    pub fn poll(&mut self) -> Result<ActorAnimationStep, ActorAnimationError> {
        let role = self.controller.inner::<RoleController>();
        let mesh = self.mesh.inner::<AnimatedMeshComponent>();
        if !role.is_active()
            || role.playback_id() != self.role_playback_id
            || role.active_animation_name() != self.name
            || mesh.playback_id() != self.playback_id
        {
            return Err(ActorAnimationError::Invalidated);
        }
        if BattlePlayback::driven(role) {
            let event = BattlePlayback::bind(role).current.take();
            let finished = event.as_ref().is_some_and(|e| e.name == "over");
            return Ok(ActorAnimationStep {
                events: event.into_iter().filter(|e| e.name != "over").collect(),
                finished,
            });
        }
        Ok(ActorAnimationStep {
            events: mesh.take_animation_events(),
            finished: mesh.morph_animation_state() == MorphAnimationState::Finished,
        })
    }
}

impl Drop for ActorAnimation {
    fn drop(&mut self) {
        let mesh = self.mesh.inner::<AnimatedMeshComponent>();
        if mesh.playback_id() == self.playback_id {
            mesh.set_capture_animation_events(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_marker_ring_reads_one_and_discards_new_messages_when_full() {
        let mut stream = BattlePlayback::default();
        for tick in 1..=9 {
            stream.post(&AnimationEvent::new(format!("work{tick}"), tick as f32));
        }
        stream.scan();
        assert_eq!(stream.current.as_ref().unwrap().name, "work1");
        stream.post(&AnimationEvent::new("over".into(), 0.));
        for index in 2..=7 {
            stream.scan();
            assert_eq!(
                stream.current.as_ref().unwrap().name,
                format!("work{index}")
            );
        }
        stream.scan();
        assert_eq!(stream.current.as_ref().unwrap().name, "over");
        stream.scan();
        assert!(stream.current.is_none());
    }
}
