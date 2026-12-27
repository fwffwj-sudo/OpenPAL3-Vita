use std::{
    cell::{Ref, RefCell, RefMut},
    rc::Rc,
    sync::Arc,
};

use crate::openpal3::{
    asset_manager::AssetManager,
    audio_mix::{AudioChannel, Pal3AudioMix, mixed_source},
    combat::{
        audio_playback::CombatAudioBank,
        battle::BattleState,
        ending_group::{DefeatPresentation, DefeatStep, EndingEvent},
        ending_music::{EndingMusicState, EndingMusicStep, EndingMusicTask},
        ending_ui::EndingUiInput,
        lifecycle::{self, BattleId, BattleReturn, LifecycleError, StoryBattleLifecycle},
        settlement::{BattleSettlement, SettlementFailure},
    },
};

use super::persistent_state::PersistentState;
use common::store_ext::StoreExt2;
use fileformats::pal3::scene_names::SceneNames;
use radiance::{
    audio::{AudioEngine, AudioMemorySource, AudioSource, AudioSourceState, Codec as AudioCodec},
    rendering::VideoPlayer,
    video::Codec as VideoCodec,
};

struct BattleBgm {
    source: Box<dyn AudioMemorySource>,
    resume_field: bool,
}

pub struct GlobalState {
    audio_engine: Rc<dyn AudioEngine>,
    persistent_state: Rc<RefCell<PersistentState>>,
    fop_state: FopState,
    adv_input_enabled: bool,
    role_controlled: i32,

    asset_mgr: Rc<AssetManager>,
    bgm_source: Box<dyn AudioMemorySource>,
    battle_bgm: Option<BattleBgm>,
    script_battle_bgm: Option<String>,
    sound_sources: Vec<Rc<RefCell<Box<dyn AudioMemorySource>>>>,
    combat_audio: CombatAudioBank,
    ending_music: EndingMusicState,
    story_battle: StoryBattleLifecycle,
    music_mapping: SceneNames,
    video_player: Box<VideoPlayer>,
    audio_mix: Arc<Pal3AudioMix>,

    pass_through_wall: bool,
}

impl GlobalState {
    pub fn new(
        asset_mgr: Rc<AssetManager>,
        audio_engine: Rc<dyn AudioEngine>,
        persistent_state: Rc<RefCell<PersistentState>>,
    ) -> Self {
        let audio_mix = Arc::new(Pal3AudioMix::load());
        let bgm_source = mixed_source(
            audio_engine.create_source(),
            audio_mix.clone(),
            AudioChannel::Music,
        );
        let video_player = asset_mgr.component_factory().create_video_player();
        let sound_sources = vec![];
        let music_path = "/basedata/basedata/datascript/music.txt";
        let music_mapping =
            SceneNames::parse(&asset_mgr.vfs().read_to_end_from_gbk(music_path).unwrap());

        let role_controlled = if asset_mgr.game() == crate::GameType::PAL3 {
            persistent_state.borrow().role_controlled()
        } else {
            0
        };
        Self {
            persistent_state,
            audio_engine,
            fop_state: FopState::new(),
            adv_input_enabled: true,
            role_controlled,
            asset_mgr,
            bgm_source,
            battle_bgm: None,
            script_battle_bgm: None,
            sound_sources,
            combat_audio: CombatAudioBank::default(),
            ending_music: Default::default(),
            story_battle: StoryBattleLifecycle::default(),
            music_mapping,
            video_player,
            audio_mix,
            pass_through_wall: false,
        }
    }

    pub fn adv_input_enabled(&self) -> bool {
        self.adv_input_enabled
    }

    pub fn story_battle(&self) -> &StoryBattleLifecycle {
        &self.story_battle
    }
    pub fn story_battle_mut(&mut self) -> &mut StoryBattleLifecycle {
        &mut self.story_battle
    }

    pub fn request_story_battle(&mut self, enemies: [i32; 6]) -> Result<BattleId, LifecycleError> {
        let id = self.story_battle.request(enemies, self.adv_input_enabled)?;
        self.adv_input_enabled = false;
        Ok(id)
    }

    pub(crate) fn request_encounter(
        &mut self,
        role: u8,
        enemies: [i32; 6],
        opening: crate::openpal3::combat::timeline::Opening,
    ) -> Result<BattleId, LifecycleError> {
        let id = self
            .story_battle
            .request_encounter(role, enemies, self.adv_input_enabled, opening)?;
        self.adv_input_enabled = false;
        Ok(id)
    }

    pub(crate) fn cancel_encounter(&mut self, id: BattleId) -> Result<(), LifecycleError> {
        self.adv_input_enabled = self.story_battle.cancel_encounter(id)?;
        Ok(())
    }

    pub(crate) fn escape_encounter(
        &mut self,
        id: BattleId,
        battle: &BattleState,
        reward_group_available: bool,
        defeat: Option<&BattleSettlement>,
    ) -> Result<(), lifecycle::SettlementError<SettlementFailure>> {
        let persistent = &self.persistent_state;
        let data = self.asset_mgr.stats_data();
        self.story_battle.escape_encounter(id, || {
            let mut state = persistent.borrow_mut();
            let plan = match defeat {
                Some(staged) => staged.prepare_escape_after_defeat(
                    battle,
                    &state,
                    &data,
                    reward_group_available,
                )?,
                None => {
                    BattleSettlement::prepare_escape(battle, &state, &data, reward_group_available)?
                }
            };
            plan.commit(&mut state).map(|_| ())
        })
    }

    pub fn take_battle_return(
        &mut self,
        id: BattleId,
    ) -> Result<Option<BattleReturn>, LifecycleError> {
        let action = self.story_battle.take_return(id)?;
        if let Some(action) = action {
            self.stop_combat_travel_sounds();
            self.end_battle_bgm(matches!(action, BattleReturn::ContinueStory { .. }));
        }
        if let Some(BattleReturn::ContinueStory { restore_input }) = action {
            self.adv_input_enabled = restore_input;
        }
        Ok(action)
    }

    pub fn settle_story_battle(
        &mut self,
        id: BattleId,
        battle: &BattleState,
        reward_group_available: bool,
    ) -> Result<BattleReturn, lifecycle::SettlementError<SettlementFailure>> {
        let outcome = self
            .story_battle
            .settlement_outcome(id)
            .map_err(lifecycle::SettlementError::Lifecycle)?;
        let data = self.asset_mgr.stats_data();
        let plan = BattleSettlement::prepare(
            battle,
            &self.persistent_state.borrow(),
            &data,
            outcome,
            reward_group_available,
        )
        .map_err(lifecycle::SettlementError::Commit)?;
        self.commit_story_battle_settlement(id, plan)
    }

    pub(crate) fn commit_story_battle_settlement(
        &mut self,
        id: BattleId,
        plan: BattleSettlement,
    ) -> Result<BattleReturn, lifecycle::SettlementError<SettlementFailure>> {
        let persistent = self.persistent_state.clone();
        self.story_battle
            .settle(id, || plan.commit(&mut persistent.borrow_mut()).map(|_| ()))
    }

    pub fn set_adv_input_enabled(&mut self, adv_input_enabled: bool) {
        self.adv_input_enabled = adv_input_enabled
    }

    pub fn role_controlled(&self) -> i32 {
        self.role_controlled
    }

    pub fn set_role_controlled(&mut self, role_controlled: i32) {
        self.role_controlled = role_controlled;
        if self.asset_mgr.game() == crate::GameType::PAL3 {
            self.persistent_state
                .borrow_mut()
                .set_role_controlled(role_controlled);
        }
    }

    pub fn play_bgm(&mut self, name: &str) {
        self.play_script_bgm(name, false);
    }

    pub(crate) fn play_script_bgm(&mut self, name: &str, before_battle: bool) {
        self.script_battle_bgm = None;
        let Ok(data) = self.asset_mgr.load_music_data(name) else {
            return;
        };
        self.bgm_source.set_data(data, AudioCodec::Mp3);
        self.bgm_source.play(true);
        if before_battle && self.bgm_source.state() == AudioSourceState::Playing {
            self.script_battle_bgm = Some(name.to_owned());
        }
    }

    pub(crate) fn start_battle_bgm(&mut self, scene: &str, block: &str) {
        if self.battle_bgm.is_some() {
            return;
        }
        // The SCE cue has been playing throughout loading. Keep its playback
        // position instead of starting a second, map-selected MP3 over it.
        if let Some(track) = self.script_battle_bgm.as_deref()
            && self
                .story_battle
                .current()
                .is_some_and(|r| r.encounter_role.is_none())
            && self.bgm_source.state() == AudioSourceState::Playing
        {
            log::info!("PAL3 continuing script music {track} in {scene}/{block}");
            return;
        }
        self.script_battle_bgm = None;
        let mapped = self.music_mapping.lookup("combat", &format!("{scene}_{block}"))
            .or_else(|| self.music_mapping.lookup("combat", scene));
        // Some scripted encounters have no scene entry in the original table.
        let track = mapped.unwrap_or("PI24");
        if track.eq_ignore_ascii_case("NONE") {
            return;
        }
        let data = match self.asset_mgr.load_music_data(track) {
            Ok(data) => data,
            Err(error) => {
                log::warn!("PAL3 battle music {track} unavailable in {scene}/{block}: {error}");
                return;
            }
        };
        let mut source = mixed_source(
            self.audio_engine.create_source(),
            self.audio_mix.clone(),
            AudioChannel::Music,
        );
        source.set_data(data, AudioCodec::Mp3);
        source.play(true);
        if source.state() != AudioSourceState::Playing {
            log::warn!("PAL3 battle music {track} could not start");
            return;
        }
        let resume_field = self.bgm_source.state() == AudioSourceState::Playing;
        if resume_field {
            self.bgm_source.pause();
        }
        log::info!("PAL3 battle music {track} in {scene}/{block}");
        self.battle_bgm = Some(BattleBgm { source, resume_field });
    }

    pub(crate) fn has_battle_bgm(&self) -> bool {
        self.battle_bgm.is_some() || self.script_battle_bgm.is_some()
    }

    pub(crate) fn ending_bgm_source(&mut self) -> &mut dyn AudioSource {
        match self.battle_bgm.as_mut() {
            Some(battle) => battle.source.as_mut(),
            None => self.bgm_source.as_mut(),
        }
    }

    pub(crate) fn end_battle_bgm(&mut self, restore_field: bool) {
        self.script_battle_bgm = None;
        let Some(mut battle) = self.battle_bgm.take() else {
            return;
        };
        battle.source.stop();
        if restore_field && battle.resume_field {
            self.bgm_source.resume();
            log::info!("PAL3 field music resumed after battle");
        }
    }

    pub fn play_default_bgm(&mut self) {
        if self.bgm_source.state() != AudioSourceState::Stopped {
            return;
        }

        let (scene_name, sub_scene_name) = {
            let p_state = self.persistent_state.borrow();
            (
                p_state.scene_name().unwrap().to_lowercase(),
                p_state.sub_scene_name().unwrap().to_lowercase(),
            )
        };

        if let Some(name) = self
            .music_mapping
            .lookup("scene", &format!("{scene_name}_{sub_scene_name}"))
            .or_else(|| self.music_mapping.lookup("scene", &scene_name))
        {
            let name = name.to_string();
            if name != "NONE" {
                self.play_bgm(&name);
            } else {
                self.bgm_source.stop();
            }
        }
    }

    pub fn bgm_source(&mut self) -> &mut dyn AudioSource {
        self.bgm_source.as_mut()
    }

    pub fn advance_ending_music(
        &mut self,
        task: &mut EndingMusicTask,
        now: f32,
        manage_music: bool,
        cancelled: bool,
        group_valid: bool,
    ) -> anyhow::Result<EndingMusicStep> {
        let step = task.advance_to(
            now,
            manage_music,
            cancelled,
            group_valid,
            &mut self.ending_music,
        )?;
        // This host currently has one BGM stream. The other native stream
        // slots are empty, not sound-effect voices or the user's volume mixer.
        step.apply(&mut [Some(self.bgm_source.as_mut()), None, None]);
        Ok(step)
    }

    /// Applies audio in native callback order; the UI owner consumes the
    /// returned UI steps and still owns the camera/other presentation groups.
    pub fn advance_defeat_ending(
        &mut self,
        ending: &mut DefeatPresentation,
        now: f32,
        input: EndingUiInput,
        manage_music: bool,
        group_valid: bool,
    ) -> anyhow::Result<DefeatStep> {
        let step = ending.advance_to(
            now,
            input,
            manage_music,
            group_valid,
            &mut self.ending_music,
        )?;
        for event in &step.events {
            match event {
                EndingEvent::Music(music) => {
                    music.apply(&mut [Some(self.bgm_source.as_mut()), None, None]);
                }
                EndingEvent::Ui(ui) => ui.play_audio(self)?,
            }
        }
        Ok(step)
    }

    pub fn video_player(&mut self) -> &mut VideoPlayer {
        self.video_player.as_mut()
    }

    /// Battle clips share the decoder and audio engine, but own their
    /// stream and texture independently of the story player and gallery.
    pub(crate) fn play_battle_movie(
        &self,
        reader: Box<dyn radiance::utils::SeekRead>,
    ) -> Option<Box<VideoPlayer>> {
        let factory = self.asset_mgr.component_factory();
        let mut player = factory.create_video_player();
        player.play(factory, self.audio_engine.clone(), reader, VideoCodec::Bik, false)?;
        Some(player)
    }

    pub fn play_movie(&mut self, name: &str) -> Option<(u32, u32)> {
        if self.asset_mgr.game() == crate::GameType::PAL3 {
            crate::openpal3::movie_gallery::record_movie(name);
        }
        let reader = self
            .asset_mgr
            .try_load_movie_data(name)
            .inspect_err(|error| log::warn!("Cannot read PAL3 movie {name}: {error}"))
            .ok()?;
        let factory = self.asset_mgr.component_factory();
        self.video_player.play(
            factory,
            self.audio_engine.clone(),
            reader,
            VideoCodec::Bik,
            false,
        )
    }

    pub fn asset_mgr(&self) -> Rc<AssetManager> {
        self.asset_mgr.clone()
    }

    pub fn persistent_state(&self) -> Ref<'_, PersistentState> {
        self.persistent_state.borrow()
    }

    pub fn menu_state(&self) -> crosscom::ComRc<crate::openpal3::comdef::IPal3MenuState> {
        crate::openpal3::menu_state::Pal3MenuState::create_with_persisted_audio(
            self.persistent_state.clone(),
            (self.asset_mgr.game() == crate::GameType::PAL3).then(|| self.asset_mgr.stats_data()),
            self.audio_mix.clone(),
            self.asset_mgr.scene_names(),
        )
    }

    pub fn persistent_state_mut(&mut self) -> RefMut<'_, PersistentState> {
        self.persistent_state.borrow_mut()
    }

    pub fn add_sound_source(&mut self, source: Rc<RefCell<Box<dyn AudioMemorySource>>>) {
        self.sound_sources.push(source);
    }

    pub fn create_sound_source(&self) -> Box<dyn AudioMemorySource> {
        mixed_source(
            self.audio_engine.create_source(),
            self.audio_mix.clone(),
            AudioChannel::Sound,
        )
    }

    pub(crate) fn prepare_combat_hit_sound(&mut self, name: &str) {
        let assets = &self.asset_mgr;
        let engine = &self.audio_engine;
        let mix = &self.audio_mix;
        if let Err(error) = self.combat_audio.prepare_hit_sound(
            name,
            |name| assets.load_snd_data(name),
            || mixed_source(engine.create_source(), mix.clone(), AudioChannel::Sound),
        ) {
            log::warn!("PAL3 could not prepare {name}, will retry at its marker: {error}");
        }
    }

    pub fn play_combat_sound(&mut self, name: &str) -> std::io::Result<()> {
        self.play_combat_sound_with_looping(name, false)
    }

    pub fn play_combat_sound_with_looping(
        &mut self,
        name: &str,
        looping: bool,
    ) -> std::io::Result<()> {
        let assets = &self.asset_mgr;
        let engine = &self.audio_engine;
        let mix = &self.audio_mix;
        let start = std::time::Instant::now();
        let source = self.combat_audio.play_with_looping(
            name,
            looping,
            |name| assets.load_snd_data(name),
            || mixed_source(engine.create_source(), mix.clone(), AudioChannel::Sound),
        )?;
        let elapsed = start.elapsed().as_millis();
        if elapsed >= 20 {
            log::info!("PAL3 slow combat cue {name}: {elapsed}ms looping={looping}");
        }
        if !self
            .sound_sources
            .iter()
            .any(|playing| Rc::ptr_eq(playing, &source))
        {
            self.add_sound_source(source);
        }
        Ok(())
    }

    pub fn stop_combat_sound(&mut self, name: &str) {
        self.combat_audio.stop(name);
    }

    pub fn stop_combat_travel_sounds(&mut self) {
        for name in ["we011", "we011b", "we012", "we013", "we014"] {
            self.stop_combat_sound(name);
        }
    }

    pub fn remove_sound_source(&mut self, source: Rc<RefCell<Box<dyn AudioMemorySource>>>) {
        self.sound_sources
            .iter()
            .position(|s| Rc::ptr_eq(s, &source))
            .map(|p| self.sound_sources.remove(p));
    }

    pub fn fop_state_mut(&mut self) -> &mut FopState {
        &mut self.fop_state
    }

    pub fn update(&mut self, _delta_sec: f32) {
        if self.bgm_source.state() == AudioSourceState::Playing {
            self.bgm_source.update();
        }
        if let Some(battle) = self.battle_bgm.as_mut() {
            battle.source.update();
        }

        self.remove_stopped_sound_sources();
        for source in &mut self.sound_sources {
            if source.borrow().state() == AudioSourceState::Playing {
                source.borrow_mut().update();
            }
        }
    }

    fn remove_stopped_sound_sources(&mut self) {
        self.sound_sources
            .retain(|s| s.borrow().state() != AudioSourceState::Stopped);
    }

    pub fn pass_through_wall(&self) -> bool {
        self.pass_through_wall
    }

    pub fn pass_through_wall_mut(&mut self) -> &mut bool {
        &mut self.pass_through_wall
    }
}

pub enum Fop {
    And,
    Or,
}

pub struct FopState {
    lhs: Option<bool>,
    op: Option<Fop>,
}

impl FopState {
    pub fn new() -> Self {
        Self {
            lhs: None,
            op: None,
        }
    }

    pub fn push_value(&mut self, value: bool) {
        self.lhs = match (&self.lhs, &self.op) {
            (Some(lhs), Some(Fop::And)) => Some(*lhs && value),
            (Some(lhs), Some(Fop::Or)) => Some(*lhs || value),
            (_, _) => Some(value),
        }
    }

    pub fn set_op(&mut self, op: Fop) {
        self.op = Some(op);
    }

    pub fn reset(&mut self) {
        self.lhs = None;
        self.op = None;
    }

    pub fn value(&self) -> Option<bool> {
        self.lhs
    }
}
