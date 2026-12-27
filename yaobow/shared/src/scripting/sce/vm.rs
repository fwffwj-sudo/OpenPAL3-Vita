use crate::openpal3::asset_manager::AssetManager;
use crate::openpal3::loaders::sce_loader::SceFile;
use crate::openpal3::states::global_state::GlobalState;

use super::{SceCommand, SceState, commands::*, emote::SceCommandRoleEmote};
use crosscom::ComRc;
use encoding::{DecoderTrap, Encoding};
use imgui::*;
use log::{debug, error, warn};
use radiance::comdef::{IDirector, ISceneManager};
use radiance::radiance::UiManager;
use radiance::{audio::AudioEngine, input::InputEngine};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

pub struct SceExecutionOptions {
    pub proc_hooks: Vec<Box<dyn SceProcHooks>>,
}

pub trait SceProcHooks {
    fn proc_begin(&self, sce_name: &str, proc_id: u32, global_state: &mut GlobalState);
    fn proc_end(&self, sce_name: &str, proc_id: u32, global_state: &mut GlobalState);

    // Report the actual caller of a scene change. Several loads occur
    // inside one cinematic, before the next field input can observe it.
    #[cfg(test)]
    fn scene_load(&self, _source: &str, _proc_id: u32, _offset: usize) {}
    #[cfg(test)]
    fn scene_ready(&self, _map: &str, _room: &str) {}
}

pub struct SceVm {
    state: SceState,
    loading_snapshot: Option<std::ops::Range<usize>>,
    ui: Rc<UiManager>,
    scene_manager: ComRc<ISceneManager>,

    debug_proc: String,
    debug_scn_name: String,
    debug_scn_subname: String,
    debug_main_story: String,
}

impl SceVm {
    pub(crate) fn world_map_open(&self) -> bool {
        self.state.context.waits().any(|cmd| cmd.world_map_open())
    }

    pub(crate) fn recover_story_lessons(&mut self) {
        let data = self.state.asset_mgr().stats_data();
        let mut state = self.global_state_mut().persistent_state_mut();
        // Only use flags that imply the grant on every path. Q05/1302,
        // for example, sets -32752 on both branches but teaches on one.
        let pending = [
            (6204, -32761, 5..=5),
            (6223, -32758, 1..=1),
            (6202, -32754, 1..=1),
            (6224, -32748, 2..=2),
            (6208, -32743, 1..=1),
            (6210, -32742, 2..=3),
            (6206, -32734, 1..=2),
        ].into_iter().filter_map(|(product, var, range)| {
            (state.get_global(var).is_some_and(|v| range.contains(&v))
                && !state.formulas.contains_key(&product))
                .then_some(product)
        }).collect::<Vec<_>>();

        // M10/1005 and M22/1008 are unconditional main-story grants.
        // Never infer a side quest from the main-story counter.
        for (role, id, var, range) in [
            (0, 4103, -32762, 3..=3),
            (1, 4201, -32756, 4..=4),
            (0, 4104, -32755, 3..=4),
            (2, 4305, -32741, 1..=1),
            (3, 4402, -32737, 2..=3),
            (0, 4101, i16::MIN, 50100..=151100),
            (0, 4106, i16::MIN, 131000..=151100),
        ] {
            if state.get_global(var).is_some_and(|v| range.contains(&v))
                && state.magic().progress(role, id).is_none()
            {
                state.magic_mut().learn(role, id, &data);
            }
        }
        drop(state);
        // Blocking commands run serially. Resolve the available learners
        // when each picker opens, as an earlier choice may fill a role.
        for product in pending {
            self.state.context.task_mut().waits.push(Box::new(SceCommandRecipe::new(product as i32)));
        }
    }

    pub(crate) fn open_world_map(&mut self) {
        if !self.is_busy() && self.state.asset_mgr().game() == crate::GameType::PAL3 {
            self.state.context.task_mut().waits.push(Box::new(SceCommandSwitchRs::new(13)));
        }
    }

    pub fn is_busy(&self) -> bool {
        self.state.global_state().story_battle().suspended()
            || !self.state.global_state().adv_input_enabled()
            || self.state.context().is_running()
            || self.state.context().waits().next().is_some()
    }

    pub fn new(
        audio_engine: Rc<dyn AudioEngine>,
        input_engine: Rc<RefCell<dyn InputEngine>>,
        ui: Rc<UiManager>,
        scene_manager: ComRc<ISceneManager>,
        sce: SceFile,
        sce_name: String,
        asset_mgr: Rc<AssetManager>,
        global_state: GlobalState,
        options: Option<SceExecutionOptions>,
        dialog_renderer: ComRc<crate::openpal3::comdef::IPal3DialogRenderer>,
        status_renderer: ComRc<crate::openpal3::comdef::IPal3StatusRenderer>,
    ) -> Self {
        let state = SceState::new(
            input_engine.clone(),
            audio_engine.clone(),
            ui.clone(),
            asset_mgr.clone(),
            Rc::new(sce),
            sce_name,
            global_state,
            options,
            dialog_renderer,
            status_renderer,
        );

        Self {
            state,
            loading_snapshot: None,
            ui,
            scene_manager,
            debug_proc: String::from(""),
            debug_scn_name: String::from(""),
            debug_scn_subname: String::from(""),
            debug_main_story: String::from(""),
        }
    }

    pub fn update(&mut self, delta_sec: f32) -> Option<ComRc<IDirector>> {
        // Restart before the mixer removes stopped sources.
        self.state
            .repeating_sounds
            .retain_mut(|sound| !sound.poll());
        self.state.global_state_mut().update(delta_sec);
        if self.state.global_state().story_battle().suspended() {
            return None;
        }
        if self.state.asset_mgr().game() == crate::GameType::PAL3 {
            if self.state.fast_forward() {
                self.state.emotes.advance(None, 0.);
            } else if !self.is_loading() {
                self.state
                    .emotes
                    .advance(self.scene_manager.scene(), delta_sec);
            }
        }
        self.draw_curtain();
        let next = self.advance_script(delta_sec);
        if self.state.asset_mgr().game() == crate::GameType::PAL3
            && !self.is_loading()
            && !self.state.global_state().story_battle().suspended()
        {
            let fast = self.state.fast_forward();
            let field = &mut self.state.field;
            field.update(
                &self.scene_manager,
                delta_sec,
                fast,
                &mut self.state.curtain,
            );
            if let Some(scene) = self.scene_manager.scene() {
                self.state
                    .emotes
                    .draw(&scene, &self.ui, &self.state.asset_mgr);
            }
        }
        next
    }

    fn advance_script(&mut self, delta_sec: f32) -> Option<ComRc<IDirector>> {
        // 0x4323C0 snapshots the registry. A staged 63 suspends that
        // snapshot, including its end index, until scene I/O is complete.
        let mut snapshot = self
            .loading_snapshot
            .take()
            .unwrap_or(0..self.state.context.tasks.len());
        let mut extra = false;
        loop {
            let mut loaded = false;
            for index in snapshot.clone() {
                self.state.context.current = index;
                let mut waits = std::mem::take(&mut self.state.context.task_mut().waits);
                loaded |= self.tick_task(&mut waits, delta_sec);
                let loading = waits.iter().any(|cmd| cmd.loads_scene());
                self.state.context.task_mut().waits = waits;
                if loading {
                    self.loading_snapshot = Some(index..snapshot.end);
                    return None;
                }
                if self.state.global_state().story_battle().suspended() {
                    break;
                }
            }
            // Keep the battle owner selected until the director hands control back.
            if self.state.global_state().story_battle().suspended() {
                return None;
            }
            let ctx = &mut self.state.context;
            ctx.tasks
                .retain(|t| !t.stack.is_empty() || !t.waits.is_empty());
            if ctx.tasks.is_empty() {
                ctx.tasks.push(ScriptTask::default());
                ctx.current = 0;
                self.state.global_state_mut().set_adv_input_enabled(true);
                self.state
                    .render_status(delta_sec, self.scene_manager.clone());
                break;
            }
            ctx.current = ctx.tasks.len() - 1;
            // 0x4058E3..0x405905 allows one more dispatch before world update.
            if !loaded || extra {
                break;
            }
            extra = true;
            snapshot = 0..self.state.context.tasks.len();
        }
        None
    }

    // Returns true only when a PAL3 scene loader finished this tick.
    fn tick_task(&mut self, waits: &mut Vec<Box<dyn SceCommand>>, delta_sec: f32) -> bool {
        let ui = self.ui.ui();
        let mut loaded = false;
        if let Some(index) = waits.iter().position(|cmd| cmd.blocks_script()) {
            if !waits[index].update(self.scene_manager.clone(), ui, &mut self.state, delta_sec) {
                return false;
            }
            loaded = waits.remove(index).loads_scene()
                && self.state.asset_mgr().game() == crate::GameType::PAL3;
            #[cfg(test)]
            if loaded && let Some(options) = &self.state.context.options {
                use crate::openpal3::{directors::SceneManagerExtensions, scene::ScnScene};
                // Check the actual registered room before a second load
                // in the same cutscene can replace it.
                if let Some(component) = self.scene_manager.scn_scene() {
                    let scene = component.inner::<ScnScene>();
                    for hook in &options.proc_hooks {
                        hook.scene_ready(scene.name(), scene.sub_name());
                    }
                }
            }
            if !loaded || (!waits.is_empty() && self.state.run_mode() == 1) {
                return loaded;
            }
        } else if !waits.is_empty() {
            waits.retain_mut(|cmd| {
                !cmd.update(self.scene_manager.clone(), ui, &mut self.state, delta_sec)
            });
            // 0x4322C0 never fetches on the tick that retires a wait.
            return false;
        }
        while let Some(mut cmd) = self.state.get_next_cmd() {
            cmd.initialize(self.scene_manager.clone(), &mut self.state);
            if !cmd.update(self.scene_manager.clone(), ui, &mut self.state, delta_sec) {
                let blocks = cmd.blocks_script();
                waits.push(cmd);
                if blocks {
                    break;
                }
            }
            if self.state.run_mode() == 1 && !waits.is_empty() {
                break;
            }
        }
        loaded
    }

    fn draw_curtain(&mut self) {
        let curtain = self.state().curtain();
        if curtain == 0. {
            return;
        }

        self.state_mut().render_curtain();
    }

    pub fn render_debug(&mut self, _scene_manager: ComRc<ISceneManager>, ui: &Ui) {
        ui.text(format!(
            "Active commands: {}",
            self.state.context().waits().count()
        ));

        imgui::InputText::new(ui, "Sce Proc Id", &mut self.debug_proc).build();
        if ui.button("Execute") {
            println!("{}", self.debug_proc);
            if let Ok(id) = self.debug_proc.parse::<u32>() {
                self.call_proc(id);
            }
        }

        imgui::InputText::new(ui, "Target Scn Name", &mut self.debug_scn_name).build();
        imgui::InputText::new(ui, "Target Scn SubName", &mut self.debug_scn_subname).build();
        if ui.button("Load") {
            self.state
                .context_mut()
                .task_mut()
                .waits
                .push(Box::new(SceCommandLoadScene::new(
                    self.debug_scn_name.to_string(),
                    self.debug_scn_subname.to_string(),
                )));
        }

        imgui::InputText::new(ui, "Main Story", &mut self.debug_main_story).build();
        if ui.button("Set") {
            if let Ok(value) = self.debug_main_story.parse::<i32>() {
                self.state
                    .context_mut()
                    .task_mut()
                    .waits
                    .push(Box::new(SceCommandLet::new(-32768, value)));
            }
        }

        let commands = self
            .state
            .context()
            .waits()
            .fold("".to_string(), |acc, next| {
                format!("{}\n{}", acc, next.debug())
            });
        ui.text(format!("{}", commands));
    }

    pub fn call_proc(&mut self, proc_id: u32) {
        self.state.call_proc(proc_id)
    }

    pub(crate) fn enter_nav_region(&mut self, scene: &crate::openpal3::scene::ScnScene, id: u32) {
        let mut target = id;
        if self.state.asset_mgr().game() == crate::GameType::PAL3 {
            let block = scene.sub_name();
            if scene.name().eq_ignore_ascii_case("q01")
                && matches!((block, id), ("1", 389) | ("2", 363) | ("3", 347) | ("4", 331))
                && !self.state.context().has_proc(id)
            {
                // The four pawnshop exteriors refer to missing procedures.
                // Each matching hall exit loads Q01/d at the same front door.
                target = id + 1;
            }
            if scene.name().eq_ignore_ascii_case("m22") {
                let story = self.state.global_state().persistent_state().get_global(i16::MIN);
                // Older builds could save after 107 without ever running the
                // callback. Recover on the original slope or the unused exit
                // of the intervening scene, only at the corresponding stage.
                match (block, id, story) {
                    ("1", 1001, Some(130400)) => target = 1003,
                    ("2", 102, Some(130400)) if !self.state.context().has_proc(id) => target = 1003,
                    ("2", 102, Some(130500)) if !self.state.context().has_proc(id) => target = 1004,
                    _ => {}
                }
            }
        }
        self.call_proc(target);
    }

    pub(crate) fn take_field_yaw(&mut self) -> Option<f32> {
        self.state.field.pending_yaw.take()
    }

    pub fn state(&self) -> &SceState {
        &self.state
    }

    #[cfg(all(test, target_os = "windows"))]
    pub(crate) fn script_progress(&self) -> (Option<usize>, usize, bool) {
        let pc = self
            .state
            .context()
            .task()
            .stack
            .last()
            .map(|p| p.program_counter);
        (
            pc,
            self.state.context().waits().count(),
            self.state.field.object.is_some(),
        )
    }

    #[cfg(all(test, target_os = "windows"))]
    pub(crate) fn task_progress(&self) -> Vec<(u32, usize, i32, usize)> {
        self.state
            .context
            .tasks
            .iter()
            .filter_map(|task| {
                let p = task.stack.last()?;
                Some((p.proc_id, p.program_counter, p.run_mode, task.waits.len()))
            })
            .collect()
    }

    #[cfg(all(test, target_os = "windows"))]
    pub(crate) fn scripted_camera(&self) -> Option<(bool, f32)> {
        let field = &self.state.field;
        Some((field.tracking, field.camera?.radius))
    }

    pub fn is_loading(&self) -> bool {
        self.state.context().waits().any(|cmd| cmd.loads_scene())
    }

    pub fn state_mut(&mut self) -> &mut SceState {
        &mut self.state
    }

    pub fn global_state(&self) -> &GlobalState {
        &self.state.global_state
    }

    pub fn global_state_mut(&mut self) -> &mut GlobalState {
        &mut self.state.global_state
    }
}

macro_rules! command {
    ($self:ident, $cmd:ident :: $variant:ident($param:ident : $ty:ident)) => {{
        let $param = data_read::$ty($self);
        debug!(concat!(stringify!($cmd), "::", stringify!($variant), " {:?}"), $param);
        Some(Box::new($cmd::$variant($param)))
    }};

    ($self: ident, $cmd_name: ident $(, $param_names: ident : $param_types: ident)* $(,)*) => {
        command! {@reverse_arg $self, $cmd_name $(, $param_names : $param_types)* [] [$(, $param_names)*]}
    };

    (@reverse_arg $self: ident, $cmd_name: ident, $param_name: ident : $param_type: ident $(, $param_names: ident : $param_types: ident)* [$(, $reversed_names: ident : $reversed_types: ident)*] [$(, $asc_param_names :ident)*]) => {
        command! {@reverse_arg $self, $cmd_name $(, $param_names : $param_types)* [, $param_name : $param_type $(, $reversed_names : $reversed_types)*] [$(, $asc_param_names)*]}
    };

    (@reverse_arg $self: ident, $cmd_name: ident [$(, $reversed_names: ident : $reversed_types: ident)*] [$(, $asc_param_names :ident)*]) => {
        command! {@inner $self, $cmd_name $(, $reversed_names : $reversed_types)* [] [$(, $asc_param_names)*]}
    };

    (@inner $self: ident, $cmd_name: ident $(, $param_names: ident : $param_types: ident)* [$(, $evaluated: ident)*] [$(, $asc_param_names :ident)*]) => {
        {
            $(let $param_names = data_read::$param_types($self);)*
            debug!(concat!("{} ", $(concat!("{", stringify!($asc_param_names), ":?} "), )*), stringify!($cmd_name), $($asc_param_names=$asc_param_names, )*);
            Some(Box::new($cmd_name::new($($asc_param_names),*)))
        }
    };
}

macro_rules! nop_command {
    ($self: ident, $cmd_name: ident $(, $param_types: ident)* $(,)*) => {
        nop_command! {@reverse_arg $self, $cmd_name $(, $param_types)* []}
    };

    (@reverse_arg $self: ident, $cmd_name: ident, $param_type: ident $(, $param_types: ident)* [$(, $reversed_types: ident)*]) => {
        nop_command! {@reverse_arg $self, $cmd_name $(, $param_types)* [, $param_type $(, $reversed_types)*]}
    };

    (@reverse_arg $self: ident, $cmd_name: ident [$(, $reversed_types: ident)*]) => {
        nop_command! {@inner $self, $cmd_name $(, $reversed_types)*}
    };

    (@inner $self: ident, $cmd_name: ident $(, $param_types: ident)*) => {
        {
            $(let _ = data_read::$param_types($self); )*
            warn!("Unimplemented command: {}", stringify!($cmd_name));
            Some(Box::new(SceCommandNop::new()))
        }
    };
}

pub struct SceProcContext {
    sce: Rc<SceFile>,
    proc_id: u32,
    source_name: String,
    pub(super) run_mode: i32,
    program_counter: usize,
    local_vars: HashMap<i16, i32>,
    dlgsel: i32,
    // Resume a multi-stage command only after its child script returns.
    // A normal wait here would also block the child's dialogue.
    continuation: Option<Box<dyn SceCommand>>,
}

#[cfg(test)]
mod guide_tests {
    use super::*;
    use crate::openpal3::loaders::sce_loader::{SceProc, SceProcHeader};

    #[test]
    fn shipped_guide_opcode_reads_three_reversed_operands_and_finishes() {
        let name = "_YLF_m01_1".to_string();
        let sce = Rc::new(SceFile {
            proc_num: 1,
            proc_headers: vec![SceProcHeader {
                id: 2102,
                offset: 0,
                name: name.clone(),
            }],
            procs: HashMap::from([(
                2102,
                SceProc {
                    id: 2102,
                    name,
                    local_vars: vec![],
                    inst: vec![154, 0, 0, 0, 19, 1, 0, 0, 193, 0, 0, 0, 0, 0, 0, 0],
                },
            )]),
        });
        let mut context = SceProcContext::new_from_id(sce, 2102);
        let command = context.get_next_cmd().unwrap();
        assert_eq!(
            command.debug(),
            "SceCommandGuideBee { layer: 0, x: 193, z: 275 }"
        );
        assert_eq!(context.program_counter, 16);
        assert!(context.get_next_cmd().is_none());
    }
}

impl SceProcContext {
    pub fn new_from_id(sce: Rc<SceFile>, proc_id: u32) -> Self {
        let index = sce
            .proc_headers
            .iter()
            .position(|h| h.id == proc_id)
            .unwrap();
        Self::new(sce, index)
    }

    pub fn new_from_name(sce: Rc<SceFile>, proc_name: &str) -> Option<Self> {
        sce.proc_headers
            .iter()
            .position(|h| h.name.to_lowercase() == proc_name.to_lowercase())
            .and_then(|index| Some(Self::new(sce, index)))
    }

    fn new(sce: Rc<SceFile>, index: usize) -> Self {
        let proc = &sce.proc_headers[index];
        let proc_id = proc.id;

        debug!(
            "Start executing SceProc {} Id {} Offset {}",
            proc.name, proc.id, proc.offset
        );
        Self {
            sce,
            proc_id,
            source_name: String::new(),
            run_mode: 1,
            program_counter: 0,
            local_vars: HashMap::new(),
            dlgsel: 0,
            continuation: None,
        }
    }

    pub fn set_local(&mut self, var: i16, value: i32) {
        self.local_vars.insert(var, value);
    }

    pub fn get_local(&mut self, var: i16) -> Option<i32> {
        self.local_vars.get(&var).and_then(|v| Some(*v))
    }

    pub fn set_dlgsel(&mut self, value: i32) {
        self.dlgsel = value;
    }

    pub fn get_dlgsel(&self) -> i32 {
        self.dlgsel
    }

    /// Numeric id of this procedure in the loaded `SceFile`. Used by
    /// the agent server to surface the currently-executing proc.
    pub fn proc_id(&self) -> u32 {
        self.proc_id
    }

    fn next_for_execution(&mut self) -> Option<Box<dyn SceCommand>> {
        // This compact InvestHS procedure diverges from the main SCE table
        // at +20. Do not apply the ambiguous prefix or guess its next opcode.
        if self.program_counter == 0
            && self.proc_id == 1001
            && self.sce.proc_num == 2
            && self.sce.proc_headers.first().is_some_and(|h| h.id == 0 && h.offset == 23)
        {
            let code = &self.sce.procs[&self.proc_id].inst;
            if code.len() == 355
                && code.starts_with(&[101, 0, 1, 0, 0, 0, 67, 0])
                && code[20..24] == [0, 0, 5, 0]
            {
                self.program_counter = code.len();
                log::warn!("PAL3 compact InvestHS 1001 has an unsupported instruction layout");
                return Some(Box::new(SceCommandUnavailableActivity::Investment));
            }
        }
        self.get_next_cmd()
    }

    fn get_next_cmd(&mut self) -> Option<Box<dyn SceCommand>> {
        if self.proc_completed() {
            return None;
        }

        let cmd = data_read::i16(self);
        let access_local_var = data_read::i16(self);
        match cmd {
            1 => {
                // Idle
                command!(self, SceCommandIdle, length: f32)
            }
            2 => {
                // ScriptRunMode
                command!(self, SceCommandScriptRunMode, mode: i32)
            }
            3 => {
                // Goto
                command!(self, SceCommandGoto, offset: u32)
            }
            5 => {
                // FOP
                command!(self, SceCommandFop, op: i32)
            }
            6 => {
                // GT
                command!(self, SceCommandGt, var: i16, value: i32)
            }
            7 => {
                // LS
                command!(self, SceCommandLs, var: i16, value: i32)
            }
            8 => {
                // EQ
                command!(self, SceCommandEq, var: i16, value: i32)
            }
            9 => {
                // NEQ
                command!(self, SceCommandNeq, var: i16, value: i32)
            }
            10 => {
                // GEQ
                match access_local_var {
                    1 => command!(self, SceCommandGeq, var: i16, value: i32),
                    3 => command!(self, SceCommandGeq2, var: i16, var2: i16),
                    _ => nop_command!(self, GeqNotSupported),
                }
            }
            11 => {
                // LEQ
                command!(self, SceCommandLeq, var: i16, value: i32)
            }
            12 => {
                // TestGoto
                command!(self, SceCommandTestGoto, offset: u32)
            }
            13 => {
                // Let
                command!(self, SceCommandLet, var: i16, value: i32)
            }
            14 => {
                let rhs = match access_local_var {
                    1 => SceAddOperand::Immediate(data_read::i32(self)),
                    3 => SceAddOperand::Variable(data_read::i16(self)),
                    mask => panic!("Unsupported SCE Add mask {mask}"),
                };
                Some(Box::new(SceCommandAdd(data_read::i16(self), rhs)))
            }
            16 => {
                //Call
                command!(self, SceCommandCall, proc_id: u32)
            }
            17 => {
                // Rnd
                command!(self, SceCommandRnd, var: i16, value: i32)
            }
            19 => {
                // Between
                command!(self, SceCommandBetween, var: i16, lb: i32, rh: i32)
            }
            20 => {
                // RolePathTo
                command!(
                    self,
                    SceCommandRolePathTo,
                    role_id: i32,
                    x: i32,
                    y: i32,
                    unknown: i32
                )
            }
            21 => {
                // RoleSetPos
                command!(self, SceCommandRoleSetPos, role_id: i32, x: i32, y: i32)
            }
            22 => {
                // RoleShowAction
                command!(
                    self,
                    SceCommandRoleShowAction,
                    role_id: i32,
                    action_name: string,
                    repeat_mode: i32,
                )
            }
            23 => {
                // RoleSetFace
                command!(self, SceCommandRoleSetFace, role_id: i32, direction: i32)
            }
            24 => {
                // RoleTurnFace
                command!(self, SceCommandRoleTurnFace, role_id: i32, degree: i32)
            }
            25 => Some(Box::new(SceCommandTeam::Open)),
            26 => Some(Box::new(SceCommandTeam::Close)),
            27 => {
                // RoleInput
                command!(self, SceCommandRoleInput, enable_input: i32)
            }
            28 => {
                // RoleActive
                command!(self, SceCommandRoleActive, role: i32, active: i32)
            }
            29 => {
                // RoleScript
                command!(self, SceCommandRoleScript, role: i32, proc_id: i32)
            }
            30 => {
                // CameraFocusRole
                nop_command!(self, CameraFocusRole, i32)
            }
            31 => {
                // CameraFocusPoint
                nop_command!(self, CameraFocusPoint, f32, f32, f32)
            }
            32 => {
                // CameraPush
                nop_command!(self, CameraPush, f32, f32, i32)
            }
            33 => {
                // CameraRotate
                command!(self, SceCommandCameraRotate, to_rot_x: f32, to_rot_y: f32, duration: f32, easing: i32)
            }
            34 => {
                // CameraMove
                command!(
                    self,
                    SceCommandCameraMove,
                    position_x: f32,
                    position_y: f32,
                    position_z: f32,
                    duration: f32,
                    easing: i32,
                )
            }
            35 => command!(self, SceCommandCameraWag, yaw: f32, pitch: f32, duration: f32, easing: i32),
            36 => {
                // CameraSet
                command!(
                    self,
                    SceCommandCameraSet,
                    y_rot: f32,
                    x_rot: f32,
                    radius: f32,
                    x: f32,
                    y: f32,
                    z: f32,
                )
            }
            37 => {
                // CameraDefault
                command!(self, SceCommandCameraDefault, unknown: i32)
            }
            38 => {
                // CameraPushState
                nop_command!(self, CameraPushState)
            }
            39 => {
                // CameraPopState
                nop_command!(self, CameraPopState)
            }
            41 => command!(self, SceCommandSetRoleAtt, role: i32, selector: i32, value: i32),
            42 => {
                // LK_Ghost
                command!(self, SceCommandLkGhost, ghost: i32)
            }
            43 => {
                // FavorAdd
                command!(self, SceCommandFavorAdd, role_id: i32, amount: i32)
            }
            46 => {
                // AddItem
                command!(self, SceCommandAddItem, item_id: i32, count: i32)
            }
            47 => {
                // RemoveItem
                command!(self, SceCommandRemoveItem, item_id: i32)
            }
            48 => {
                // AddMoney
                command!(self, SceCommandAddMoney, amount: i32)
            }
            49 => {
                // GetMoney
                command!(self, SceCommandGetMoney, var: i16)
            }
            50 => {
                command!(self, SceCommandGetFavor, var: i16, role: i32)
            }
            51 => {
                // AddSkill
                command!(self, SceCommandAddSkill, role_id: i32, skill_id: i32)
            }
            52 => command!(self, SceCommandFavorRank::Highest(var: i16)),
            53 => command!(self, SceCommandFavorRank::Lowest(var: i16)),
            54 => {
                // FullRoleAtt
                command!(self, SceCommandFullRoleAtt, role_id: i32, attribute: i32)
            }
            62 => {
                // Dlg
                command!(self, SceCommandDlg, text: string)
            }
            63 => {
                // LoadScene
                command!(self, SceCommandLoadScene, name: string, sub_name: string)
            }
            65 => {
                // DlgSel
                command!(self, SceCommandDlgSel, list: list)
            }
            66 => {
                // GetDlgSel
                command!(self, SceCommandGetDlgSel, var: i16)
            }
            67 => {
                // DlgFace
                command!(self, SceCommandDlgFace, id: i32, face_name: string, left_or_right: i32)
            }
            68 => {
                command!(self, SceCommandLocationNote, text: string)
            }
            69 => {
                // FadeOut
                command!(self, SceCommandFadeOut)
            }
            70 => {
                // FadeIn
                command!(self, SceCommandFadeIn)
            }
            71 => {
                // RoleStop
                command!(self, SceCommandRoleStop, role_id: i32)
            }
            72 => {
                command!(self, SceCommandRoleEmote, role: i32, id: i32)
            }
            74 => {
                // Climb
                nop_command!(self, Climb, i32, i32)
            }
            76 => {
                // DlgTime
                command!(self, SceCommandDlgTime, text: string)
            }
            77 => {
                // GetTimeSel - temporarily use GetDlgSel
                command!(self, SceCommandGetTimeSel, var: i16)
            }
            78 => {
                command!(self, SceCommandHaveItem, item_id: i32)
            }
            79 => {
                // PlaySound
                command!(self, SceCommandPlaySound, name: string, repeat: i32)
            }
            80 => {
                // CombatBoss
                command!(self, SceCommandCombatBoss, a: i32, b: i32, c: i32, d: i32, e: i32, f: i32)
            }
            81 => {
                // FadeOutWhite
                command!(self, SceCommandFadeOutWhite)
            }
            82 => {
                command!(self, SceCommandCombatSetting, rounds: i32)
            }
            83 => {
                // CombatMustFail
                Some(Box::new(SceCommandCombatSetting::must_fail()))
            }
            85 => {
                // ObjectActive
                command!(self, SceCommandObjectActive, object_id: i32, active: i32)
            }
            86 => {
                // Caption
                nop_command!(self, Caption, string, i32)
            }
            87 => {
                command!(self, SceCommandOpenDoor, id: i32)
            }
            88 => {
                // HY_Mode
                command!(self, SceCommandHyMode, mode: i32)
            }
            89 => {
                // HY_FLY
                command!(
                    self,
                    SceCommandHyFly,
                    position_x: f32,
                    position_y: f32,
                    position_z: f32
                )
            }
            90 => command!(self, SceCommandObjectMove, id: i32, x: f32, y: f32, z: f32, duration: f32),
            91 => {
                // FadeInWhite
                command!(self, SceCommandFadeInWhite)
            }
            100 => {
                // Deal: opens the merchant named by a DealScript configuration path.
                command!(self, SceCommandOpenShop, config_path: string)
            }
            101 => command!(self, SceCommandPawnshopQuery::Rank(var: i16)),
            102 => command!(self, SceCommandSwitchRs, mode: i32),
            103 => command!(self, SceCommandOpenPawnshop, help_proc: i32),
            104 => {
                // APPR Entry
                Some(Box::new(SceCommandAppraisal::default()))
            }
            105 => Some(Box::new(SceCommandUnavailableActivity::Flies)),
            106 => command!(self, SceCommandEncamp, site: i32),
            107 => command!(self, SceCommandSkiEntry, return_proc: i32),
            108 => {
                // Get Appr
                command!(self, SceCommandGetAppr, var: i16)
            }
            109 => command!(self, SceCommandMenuEnable::Sword(value: i32)),
            110 => command!(self, SceCommandMenuEnable::Handbook(value: i32)),
            111 => command!(self, SceCommandRecipe, product: i32),
            112 => Some(Box::new(SceCommandUnavailableActivity::Cave)),
            113 => {
                // Start_HideFight
                command!(self, SceCommandStartHideFight)
            }
            115 => {
                // Movie
                command!(self, SceCommandMovie, name: string)
            }
            116 => {
                // SetRoleTexture
                nop_command!(self, SetRoleTexture, i32, string)
            }
            117 => {
                // Rotate
                nop_command!(self, Rotate, i32, i32, i32)
            }
            118 => {
                // Quake
                command!(self, SceCommandQuake, duration: f32, amplitude: f32)
            }
            119 => {
                // ShowChatRest
                // T01/T02 contain only a length-prefixed path. They also
                // lack Q07's three callback procedures (1406..1408).
                let tail = &self.sce.procs[&self.proc_id].inst[self.program_counter..];
                if let [lo, hi, path @ ..] = tail
                    && access_local_var == 0
                    && usize::from(u16::from_le_bytes([*lo, *hi])) == path.len()
                    && path.starts_with(b"DealScript\\rest\\")
                    && path.last() == Some(&0)
                {
                    let path = data_read::string(self);
                    return Some(Box::new(SceCommandShowChatRest::new(path, 0, 0, 0)));
                }
                command!(
                    self,
                    SceCommandShowChatRest,
                    config_file: string,
                    enough_money_proc: u32,
                    not_enough_money_proc: u32,
                    after_rest_proc: u32
                )
            }
            120 => command!(self, SceCommandPawnshopQuery::Policy(var: i16)),
            121 => command!(self, SceCommandPawnshopQuery::Term(var: i16)),
            122 => command!(self, SceCommandPawnshopQuery::Interest(var: i16)),
            123 => command!(self, SceCommandPawnshopQuery::Forfeiture(var: i16)),
            124 => {
                // Trigger
                command!(self, SceCommandTrigger, id: i32)
            }
            125 => {
                // SetBigMapElement
                command!(self, SceCommandSetBigMapElement, id: i32, option: i32)
            }
            126 => {
                // GetSwitch
                command!(self, SceCommandGetSwitch, sub_scene: string, id: i32, var: i16)
            }
            127 => {
                command!(self, SceCommandEntryRow, id: i32, proc_id: i32)
            }
            128 => {
                nop_command!(self, RotateInv, i32, i32, i32)
            }
            130 => {
                // Dist
                command!(self, SceCommandDist, dest: i16, other: i16)
            }
            131 => Some(Box::new(SceCommandCombatSetting::not_game_over())),
            132 => {
                // GetCombat
                command!(self, SceCommandGetCombat, var: i16)
            }
            133 => {
                // Parameters are stored in reverse order. A script may leave
                // parallel mode between Music and CombatBoss (Q02/1004).
                let unknown = data_read::i32(self);
                let name = data_read::string(self);
                let next = &self.sce.procs[&self.proc_id].inst[self.program_counter..];
                Some(Box::new(SceCommandMusic::new(name, unknown).before(next)))
            }
            134 => {
                // StopMusic
                command!(self, SceCommandStopMusic)
            }
            135 => {
                // RoleFadeOut
                nop_command!(self, RoleFadeOut, i32)
            }
            136 => {
                // RoleFadeIn
                nop_command!(self, RoleFadeIn, i32)
            }
            137 => {
                // IfInTeam
                command!(self, SceCommandIfInTeam, role_id: i32)
            }
            138 => {
                // Enable_SwordSkill
                nop_command!(self, Enable_SwordSkill, i32)
            }
            140 => {
                // Snow
                nop_command!(self, Snow, i32)
            }
            141 => {
                // ScrEft
                nop_command!(self, ScrEft, i32)
            }
            142 => {
                // CEft_Pos
                nop_command!(self, CEft_Pos, f32, f32, f32)
            }
            143 => {
                // CEft
                nop_command!(self, CEft, i32)
            }
            144 => {
                // CEft_Role
                nop_command!(self, CEft, i32)
            }
            145 => {
                // AverageLv
                command!(self, SceCommandAverageLv, role_id: i32, offset: i32)
            }
            146 => command!(self, SceCommandUnavailableActivity::Forge(callback: i32)),
            147 => command!(self, SceCommandSwitch2Menu),
            148 => {
                // CEft_Load
                nop_command!(self, CEft_Load, i32)
            }
            149 => command!(self, SceCommandGiveCloth, var: i16),
            150 => {
                // LoadAct
                nop_command!(self, LoadAct, i32, string)
            }
            152 => {
                // WaterMagic
                nop_command!(self, WaterMagic, i32)
            }
            153 => {
                // FullTeamAtt
                command!(self, SceCommandFullTeamAtt)
            }
            154 => {
                command!(self, SceCommandGuideBee, layer: i32, x: i32, z: i32)
            }
            155 => command!(self, SceCommandCameraYaw, yaw: f32),
            156 => {
                // XJ_Pic
                nop_command!(self, XJ_Pic)
            }
            157 => command!(self, SceCommandScriptNotice, text: string),
            158 => command!(self, SceCommandObjNotLoad, id: i32),
            159 => {
                // InitFlower
                nop_command!(self, InitFlower)
            }
            201 => {
                // RolePathOut
                command!(
                    self,
                    SceCommandRolePathOut,
                    role_id: i32,
                    x: i32,
                    y: i32,
                    unknown: i32
                )
            }
            202 => {
                // InTeam
                command!(self, SceCommandInTeam, role_id: i32, enabled: i32)
            }
            203 => {
                // RoleSetLayer
                command!(self, SceCommandRoleSetLayer, role_id: i32, layer: i32)
            }
            204 => {
                // RoleCtrl
                command!(self, SceCommandRoleCtrl, role_id: i32)
            }
            205 => {
                // RoleOverlap
                nop_command!(self, RoleOverlap, i32, i32)
            }
            206 => {
                // RoleScale
                nop_command!(self, RoleScale, i32, f32)
            }
            207 => {
                // RoleActAutoStand
                command!(
                    self,
                    SceCommandRoleActAutoStand,
                    role_id: i32,
                    auto_play_idle: i32
                )
            }
            208 => {
                // RoleMoveBack
                command!(self, SceCommandRoleMoveBack, role_id: i32, speed: f32)
            }
            209 => {
                // RoleFaceRole
                command!(self, SceCommandRoleFaceRole, role_id: i32, role_id2: i32)
            }
            210 => {
                // RoleTurnFaceA
                command!(self, SceCommandRoleSetFace, role_id: i32, direction: i32)
            }
            211 => {
                // TeamOpenA
                nop_command!(self, TeamOpenA)
            }
            212 => {
                // TeamCloseA
                nop_command!(self, TeamCloseA)
            }
            214 => {
                // RoleMovTo
                command!(
                    self,
                    SceCommandRoleMoveTo,
                    role_id: i32,
                    x: i32,
                    y: i32,
                    unknown: i32
                )
            }
            221 => {
                // RoleEndAction
                command!(self, SceCommandRoleEndAction, role_id: i32)
            }
            250 => command!(self, SceCommandCameraFree, enabled: i32),
            251 => command!(self, SceCommandCameraFocusObject, id: i32),
            default => {
                error!("Unsupported command: {}", default);
                self.put(4);
                panic!();
            }
        }
    }

    fn jump_to(&mut self, addr: u32) {
        self.program_counter = addr as usize;
    }

    // Hard-coded exits are valid only in the verified procedures. Match the
    // entire cleanup sequence (opcode + mask and operands as LE words).
    pub(super) fn resume_at_checked_exit(
        &mut self,
        id: u32,
        after_entry: usize,
        length: usize,
        exit: usize,
        words: &[u32],
    ) -> bool {
        let code = &self.sce.procs[&self.proc_id].inst;
        if self.proc_id != id || self.program_counter != after_entry || code.len() != length {
            return false;
        }
        let Some(bytes) = code.get(exit..exit + words.len() * 4) else {
            return false;
        };
        if !bytes.chunks_exact(4).zip(words).all(|(b, word)| b == word.to_le_bytes()) {
            return false;
        }
        self.program_counter = exit;
        true
    }

    fn put(&mut self, count: usize) {
        self.program_counter -= count;
    }

    fn read_string(&mut self, len: usize) -> String {
        let bytes = self.read(len);
        let text = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        encoding::all::GBK.decode(text, DecoderTrap::Ignore).unwrap()
    }

    fn read(&mut self, count: usize) -> &[u8] {
        let proc = self.sce.procs.get(&self.proc_id).unwrap();
        let ret = &proc.inst[self.program_counter..self.program_counter + count];
        self.program_counter += count;
        ret
    }

    fn proc_completed(&self) -> bool {
        let proc = self.sce.procs.get(&self.proc_id).unwrap();
        self.program_counter >= proc.inst.len()
    }
}

mod data_read {
    use byteorder::{LittleEndian, ReadBytesExt};

    pub(super) fn i16(context: &mut super::SceProcContext) -> i16 {
        context.read(2).read_i16::<LittleEndian>().unwrap()
    }

    pub(super) fn i32(context: &mut super::SceProcContext) -> i32 {
        context.read(4).read_i32::<LittleEndian>().unwrap()
    }

    pub(super) fn u32(context: &mut super::SceProcContext) -> u32 {
        context.read(4).read_u32::<LittleEndian>().unwrap()
    }

    pub(super) fn f32(context: &mut super::SceProcContext) -> f32 {
        context.read(4).read_f32::<LittleEndian>().unwrap()
    }

    pub(super) fn string(context: &mut super::SceProcContext) -> String {
        let len = context.read(2).read_u16::<LittleEndian>().unwrap();
        context.read_string(len as usize)
    }

    pub(super) fn list(context: &mut super::SceProcContext) -> Vec<String> {
        let len = context.read(2).read_u16::<LittleEndian>().unwrap();
        (0..len)
            .map(|_| {
                let _ = context.read(1);
                string(context)
            })
            .collect()
    }
}

#[cfg(test)]
mod gameplay_tests {
    use super::*;
    use crate::openpal3::loaders::sce_loader::{SceProc, SceProcHeader};

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; scans the runtime PAL3 1.04 script set"]
    fn shipped_story_heading_operands() {
        use std::fmt::Write;
        use std::path::Path;
        let assets = crate::openpal3::ui_art::fixture::shipped();
        let root = std::env::var("PAL3_ASSET_PATH").unwrap();
        // Use exactly the script the field loader selects. M16/M23 contain
        // additional m11.sce copies and Q17 has two archive members of one name.
        let mut maps = Vec::new();
        for entry in std::fs::read_dir(Path::new(&root).join("scene")).unwrap() {
            let path = entry.unwrap().path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("cpk"))
            {
                maps.push(
                    path.file_stem()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_ascii_uppercase(),
                );
            }
        }
        maps.sort();
        assert_eq!(maps.len(), 41);
        let mut table = String::new();
        let mut counts = [0usize; 8];
        let mut invalid = Vec::new();
        let mut total = 0;
        for map in std::iter::once("init".to_owned()).chain(maps) {
            let sce = Rc::new(if map == "init" {
                assets.load_init_sce()
            } else {
                assets.load_sce(&map)
            });
            for header in &sce.proc_headers {
                let id = header.id;
                let code = &sce.procs[&id].inst;
                let mut ctx = SceProcContext::new_from_id(sce.clone(), id);
                while !ctx.proc_completed() {
                    let pc = ctx.program_counter;
                    // Advance with the production decoder so text and operands
                    // cannot be mistaken for opcodes, including in unused branches.
                    let _cmd = ctx.next_for_execution().unwrap();
                    assert!(ctx.program_counter > pc);
                    total += 1;
                    let op = u16::from_le_bytes(code[pc..pc + 2].try_into().unwrap());
                    let Some(index) = [20, 23, 24, 201, 208, 209, 210, 214]
                        .iter()
                        .position(|&o| o == op)
                    else {
                        continue;
                    };
                    counts[index] += 1;
                    assert_eq!(&code[pc + 2..pc + 4], &[0, 0], "{map}/{id}+{pc}");
                    let args = &code[pc + 4..ctx.program_counter];
                    assert_eq!(
                        args.len(),
                        if matches!(op, 20 | 201 | 214) { 16 } else { 8 }
                    );
                    let args: Vec<_> = args
                        .chunks_exact(4)
                        .rev()
                        .map(|w| i32::from_le_bytes(w.try_into().unwrap()))
                        .collect();
                    if matches!(op, 23 | 210) && !(0..8).contains(&args[1]) {
                        invalid.push((map.clone(), id, pc, op, args[0], args[1]));
                    }
                    // Preserve the bit pattern of 208's floating-point distance.
                    let params = args
                        .iter()
                        .map(i32::to_string)
                        .collect::<Vec<_>>()
                        .join(",");
                    writeln!(table, "{map}\t{id}\t{pc}\t{op}\t0\t{params}").unwrap();
                }
                assert_eq!(ctx.program_counter, code.len());
            }
        }
        assert_eq!(total, 78631);
        assert_eq!(counts, [1134, 2030, 129, 130, 19, 2645, 965, 48]);
        assert_eq!(
            invalid,
            [4235, 4459].map(|pc| ("Q05".to_owned(), 1006, pc, 210, 11, -180))
        );
        if let Some(path) = std::env::var_os("PAL3_SCE_FACING_TSV") {
            std::fs::write(path, table).unwrap();
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; compact directory and dock camera cues"]
    fn shipped_compact_directory_and_dock_sound_boundaries() {
        let root = std::env::var("PAL3_ASSET_PATH").unwrap();
        let vfs = packfs::init_virtual_fs(root, None);
        let shop = crate::openpal3::loaders::sce_loader::sce_load_from_file(
            &vfs, "/basedata/basedata/SubGame/HockShop/Data/InvestHS.sce",
        );
        assert_eq!(shop.proc_num, 2);
        for (header, (id, offset, size)) in shop.proc_headers.iter().zip([(0, 23, 0), (1001, 48, 355)]) {
            assert_eq!((header.id, header.offset), (id, offset));
            assert_eq!(shop.procs[&id].inst.len(), size);
            assert!(!header.name.is_empty());
            assert_eq!(header.name, shop.procs[&id].name);
        }
        // The older shop dialect diverges at byte 20. Only check its known prefix.
        let shop = Rc::new(shop);
        let mut entry = SceProcContext::new_from_id(shop.clone(), 1001);
        assert_eq!(entry.next_for_execution().unwrap().debug(), "Investment");
        assert!(entry.proc_completed());
        let mut ctx = SceProcContext::new_from_id(shop, 1001);
        for pc in [6, 20] {
            assert!(ctx.get_next_cmd().is_some());
            assert_eq!(ctx.program_counter, pc);
        }
        for (scene, id, at) in [("Q03", 1601, 116), ("Q05", 1602, 96)] {
            let path = format!("/scene/{scene}/{scene}.sce");
            let sce = crate::openpal3::loaders::sce_loader::sce_load_from_file(&vfs, &path);
            let mut ctx = SceProcContext::new_from_id(Rc::new(sce), id);
            ctx.jump_to(at);
            assert!(ctx.get_next_cmd().is_some());
            assert_eq!(ctx.program_counter, at as usize + 8);
            assert_eq!(
                ctx.get_next_cmd().unwrap().debug(),
                "SceCommandPlaySound { name: \"wc017\", times: 1 }"
            );
            assert_eq!(ctx.program_counter, at as usize + 24);
            assert!(ctx.get_next_cmd().is_some()); // ObjectMove
            assert_eq!(ctx.program_counter, at as usize + 48);
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; lodging procedure with and without callbacks"]
    fn shipped_lodging_short_records_do_not_consume_the_path_as_procedure_ids() {
        let root = std::env::var("PAL3_ASSET_PATH").unwrap();
        let vfs = packfs::init_virtual_fs(root, None);
        for scene in ["T01", "T02", "Q07"] {
            let path = format!("/scene/{scene}/{scene}.sce");
            let sce = crate::openpal3::loaders::sce_loader::sce_load_from_file(&vfs, &path);
            let mut ctx = SceProcContext::new_from_id(Rc::new(sce), 1404);
            let cmd = ctx.next_for_execution().unwrap().debug();
            if scene == "Q07" {
                assert_eq!(ctx.program_counter, 46);
                assert!(cmd.contains("enough_money_proc: 1406"));
                assert!(cmd.contains("not_enough_money_proc: 1407"));
                assert!(cmd.contains("after_rest_proc: 1408"));
            } else {
                assert_eq!(ctx.program_counter, 34);
                assert!(cmd.contains("q07rest.txt"));
                assert!(cmd.contains("enough_money_proc: 0"));
                assert!(cmd.contains("not_enough_money_proc: 0"));
                assert!(cmd.contains("after_rest_proc: 0"));
            }
            assert!(ctx.proc_completed());
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH"]
    fn shipped_encamp_sites_block_until_the_matching_end_group() {
        let root = std::env::var("PAL3_ASSET_PATH").unwrap();
        let vfs = packfs::init_virtual_fs(root, None);
        for (scene, id, site) in [("M06", 119, 0), ("Q08", 185, 1), ("M15", 122, 2), ("Q14", 107, 3)] {
            let path = format!("/scene/{scene}/{scene}.sce");
            let sce = crate::openpal3::loaders::sce_loader::sce_load_from_file(&vfs, &path);
            let mut ctx = SceProcContext::new_from_id(Rc::new(sce), id);
            assert_eq!(ctx.get_next_cmd().unwrap().debug(), "SceCommandScriptRunMode { mode: 2 }");
            assert_eq!(ctx.program_counter, 8);
            let cmd = ctx.get_next_cmd().unwrap();
            assert!(cmd.blocks_script());
            assert_eq!(cmd.debug(), format!("SceCommandEncamp {{ site: {site} }}"));
            assert_eq!(ctx.program_counter, 16);
            assert_eq!(ctx.get_next_cmd().unwrap().debug(), "SceCommandScriptRunMode { mode: 1 }");
            assert!(ctx.get_next_cmd().is_none());
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; optional activities and their cancellation paths"]
    fn shipped_activity_exits_restore_input_without_running_reward_or_help_scripts() {
        use SceCommandUnavailableActivity::*;
        let root = std::env::var("PAL3_ASSET_PATH").unwrap();
        let vfs = packfs::init_virtual_fs(root, None);
        for (scene, id, at, next, activity) in [
            ("Q07", 681, 220, 224, Flies),
            ("T01", 681, 220, 224, Flies),
            ("T02", 681, 220, 224, Flies),
            ("M18", 1001, 828, 832, Cave),
            ("Q13", 1409, 0, 8, Forge(1410)),
        ] {
            let path = format!("/scene/{scene}/{scene}.sce");
            let sce = crate::openpal3::loaders::sce_loader::sce_load_from_file(&vfs, &path);
            let mut ctx = SceProcContext::new_from_id(Rc::new(sce), id);
            ctx.jump_to(at);
            assert_eq!(ctx.get_next_cmd().unwrap().debug(), format!("{activity:?}"));
            assert_eq!(ctx.program_counter, next);
            assert!(activity.resume(&mut ctx), "{scene}");
            match activity {
                Flies => assert_eq!(ctx.program_counter, 308),
                Cave => {
                    assert_eq!(ctx.program_counter, 1096);
                    assert!(ctx.get_next_cmd().is_some()); // TeamClose
                    assert_eq!(ctx.get_next_cmd().unwrap().debug(), "SceCommandCall { proc_id: 122 }");
                }
                Forge(_) => {
                    assert_eq!(ctx.program_counter, 8);
                    assert!(ctx.get_next_cmd().is_none());
                    continue;
                }
                Investment => unreachable!(),
            }
            assert_eq!(
                ctx.get_next_cmd().unwrap().debug(),
                "SceCommandRoleInput { enable_input: 1 }"
            );
            ctx.jump_to(next as u32);
            let code = &mut Rc::get_mut(&mut ctx.sce).unwrap().procs.get_mut(&id).unwrap().inst;
            code[if id == 681 { 312 } else { 1104 }] ^= 1;
            assert!(!activity.resume(&mut ctx));
            assert_eq!(ctx.program_counter, next);
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; unlocks, counters and favor branches"]
    fn shipped_menu_flags_counters_and_favor_queries_read_their_operands_and_next_pc() {
        let root = std::env::var("PAL3_ASSET_PATH").unwrap();
        let vfs = packfs::init_virtual_fs(root, None);
        for (archive, file, id, at, next, expected) in [
            ("m08", "m08", 1002, 7634, 7642, "Sword(1)"),
            ("M17", "m17", 1003, 38, 46, "Handbook(1)"),
            ("M11", "m11", 500, 26, 36, "SceCommandAdd(-32722, Immediate(1))"),
            ("M16", "m11", 500, 26, 36, "SceCommandAdd(-32722, Immediate(1))"),
            ("M23", "m11", 500, 26, 36, "SceCommandAdd(-32722, Immediate(1))"),
            ("M23", "m23", 500, 26, 36, "SceCommandAdd(-32720, Immediate(1))"),
            ("Q01", "Q01", 1808, 1666, 1672, "Highest(0)"),
            ("Q08", "Q08", 1026, 0, 6, "Highest(0)"),
            ("Q08", "Q08", 1028, 16, 22, "Highest(0)"),
            ("Q16", "Q16", 1303, 964, 970, "Highest(0)"),
            ("Q16", "Q16", 124, 352, 358, "Lowest(0)"),
        ] {
            let path = format!("/scene/{archive}/{file}.sce");
            let sce = crate::openpal3::loaders::sce_loader::sce_load_from_file(&vfs, &path);
            let mut ctx = SceProcContext::new_from_id(Rc::new(sce), id);
            ctx.jump_to(at);
            assert_eq!(ctx.get_next_cmd().unwrap().debug(), expected, "{path} {id}");
            assert_eq!(ctx.program_counter, next);
            assert!(ctx.get_next_cmd().is_some());
        }
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; Q01 pawnshop dialogue and management entry"]
    fn shipped_q01_pawnshop_reads_all_22_operands_without_losing_the_next_command() {
        let root = std::env::var("PAL3_ASSET_PATH").unwrap();
        let vfs = packfs::init_virtual_fs(root, None);
        let sce = Rc::new(crate::openpal3::loaders::sce_loader::sce_load_from_file(
            &vfs, "/scene/Q01/Q01.sce",
        ));
        for (id, interest, forfeiture, policy) in [
            (1291, 336, 664, None),
            (1292, 418, 746, None),
            (1293, 398, 766, None),
            (1294, 358, 722, Some(1068)),
            (1295, 380, 718, Some(1076)),
            (1306, 328, 600, Some(870)),
        ] {
            let mut context = SceProcContext::new_from_id(sce.clone(), id);
            for (offset, expected) in [
                (Some(36), "Term(1)"),
                (Some(interest), "Interest(2)"),
                (Some(forfeiture), "Forfeiture(3)"),
                (policy, "Policy(4)"),
            ] {
                let Some(offset) = offset else { continue };
                context.jump_to(offset);
                assert_eq!(context.get_next_cmd().unwrap().debug(), expected, "proc {id}");
                assert_eq!(context.program_counter, offset as usize + 6);
                assert!(context.get_next_cmd().is_some());
            }
        }
        let mut entry = SceProcContext::new_from_id(sce, 1326);
        assert_eq!(entry.get_next_cmd().unwrap().debug(), "SceCommandOpenPawnshop(1297)");
        assert_eq!(entry.program_counter, 8);
        assert!(entry.get_next_cmd().is_none());
    }

    #[test]
    #[ignore = "requires PAL3_ASSET_PATH; Q12 procedure 1302"]
    fn shipped_q12_field_event_decodes_both_resource_and_notice_sequences() {
        let root = std::env::var("PAL3_ASSET_PATH").unwrap();
        let vfs = packfs::init_virtual_fs(root, None);
        let sce = Rc::new(crate::openpal3::loaders::sce_loader::sce_load_from_file(
            &vfs, "/scene/Q12/Q12.sce",
        ));
        let mut context = SceProcContext::new_from_id(sce, 1302);
        let mut first = vec![];
        for (write, notices, end) in [(7096, 7180, 7241), (7421, 7465, 7526)] {
            context.jump_to(write);
            for expected in [
                "SceCommandSetRoleAtt(0, 0, 1)",
                "SceCommandSetRoleAtt(0, 2, 1)",
                "SceCommandFullRoleAtt { role_id: 0, attribute: 1 }",
            ] {
                assert_eq!(context.get_next_cmd().unwrap().debug(), expected);
            }
            assert_eq!(context.program_counter, write as usize + 44);
            context.jump_to(notices);
            let lines: Vec<_> = (0..3).map(|_| context.get_next_cmd().unwrap().debug()).collect();
            assert!(lines.iter().all(|line| line.starts_with("SceCommandScriptNotice(")));
            assert!(lines.windows(2).all(|pair| pair[0] != pair[1]));
            assert_eq!(context.program_counter, end);
            if first.is_empty() {
                first = lines;
            } else {
                assert_eq!(lines, first);
            }
        }
    }

    #[test]
    fn combat_commands_decode_all_six_slots_and_mark_story_handoff_as_blocking() {
        let mut inst = vec![];
        for word in [130i16, 3, 1, 0, 10, 3, 1, 0] {
            inst.extend_from_slice(&word.to_le_bytes());
        }
        for (opcode, arguments) in [
            (82i16, vec![-7i32]),
            (83, vec![]),
            (131, vec![]),
            (80, vec![706, 0, 703, 0, 701, 0]),
            (48, vec![25]),
            (147, vec![]),
        ] {
            inst.extend_from_slice(&opcode.to_le_bytes());
            inst.extend_from_slice(&0i16.to_le_bytes());
            for value in arguments {
                inst.extend_from_slice(&value.to_le_bytes());
            }
        }
        let sce = Rc::new(SceFile {
            proc_num: 1,
            proc_headers: vec![SceProcHeader {
                id: 500,
                offset: 0,
                name: "combat-test".into(),
            }],
            procs: HashMap::from([(
                500,
                SceProc {
                    id: 500,
                    name: "combat-test".into(),
                    local_vars: vec![],
                    inst,
                },
            )]),
        });
        let mut context = SceProcContext::new_from_id(sce, 500);
        for expected in [
            "SceCommandDist(0, 1)",
            "SceCommandGeq2(0, 1)",
            "SceCommandCombatSetting(MaxRounds(-7))",
            "SceCommandCombatSetting(MustFail)",
            "SceCommandCombatSetting(NotGameOver)",
        ] {
            assert_eq!(context.get_next_cmd().unwrap().debug(), expected);
        }
        let boss = context.get_next_cmd().unwrap();
        assert_eq!(
            boss.debug(),
            "SceCommandCombatBoss { enemies: [0, 701, 0, 703, 0, 706], waiting: false, error: None }"
        );
        assert!(boss.blocks_script());
        assert!(!boss.loads_scene());
        for loader in [
            Box::new(SceCommandLoadScene::new("q01".into(), "x".into())) as Box<dyn SceCommand>,
            Box::new(SceCommandEntryRow::new(0, 1000)),
        ] {
            assert!(loader.blocks_script());
            assert!(loader.loads_scene());
        }
        assert_eq!(
            context.get_next_cmd().unwrap().debug(),
            "SceCommandAddMoney { amount: 25 }"
        );
        let menu = context.get_next_cmd().unwrap();
        assert_eq!(menu.debug(), "SceCommandSwitch2Menu");
        assert!(menu.blocks_script());
        assert!(context.get_next_cmd().is_none());
    }

    #[test]
    fn gameplay_commands_decode_reversed_arguments_and_variable_widths() {
        let mut inst = vec![];
        for value in [42u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&(-7i32).to_le_bytes());
        for value in [202u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&(-7i32).to_le_bytes());
        inst.extend_from_slice(&4i32.to_le_bytes());
        for value in [137u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&4i32.to_le_bytes());
        for value in [51u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&4101i32.to_le_bytes());
        inst.extend_from_slice(&0i32.to_le_bytes());
        for value in [48u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&(-25i32).to_le_bytes());
        for value in [49u16, 1] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&(-10i16).to_le_bytes());
        for value in [54u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&2i32.to_le_bytes());
        inst.extend_from_slice(&6i32.to_le_bytes());
        for value in [145u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&(-2i32).to_le_bytes());
        inst.extend_from_slice(&1i32.to_le_bytes());
        for value in [153u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        for value in [43u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&(-2i32).to_le_bytes());
        inst.extend_from_slice(&1i32.to_le_bytes());
        for value in [46u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&3i32.to_le_bytes());
        inst.extend_from_slice(&6123i32.to_le_bytes());
        for value in [47u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&6123i32.to_le_bytes());
        for value in [78u16, 0] {
            inst.extend_from_slice(&value.to_le_bytes());
        }
        inst.extend_from_slice(&6123i32.to_le_bytes());
        let sce = Rc::new(SceFile {
            proc_num: 1,
            proc_headers: vec![SceProcHeader {
                id: 500,
                offset: 0,
                name: "test".into(),
            }],
            procs: HashMap::from([(
                500,
                SceProc {
                    id: 500,
                    name: "test".into(),
                    local_vars: vec![],
                    inst,
                },
            )]),
        });
        let mut context = SceProcContext::new_from_id(sce, 500);
        for expected in [
            "SceCommandLkGhost { ghost: -7 }",
            "SceCommandInTeam { role_id: 4, enabled: -7 }",
            "SceCommandIfInTeam { role_id: 4 }",
            "SceCommandAddSkill { role_id: 0, skill_id: 4101 }",
            "SceCommandAddMoney { amount: -25 }",
            "SceCommandGetMoney { var: -10 }",
            "SceCommandFullRoleAtt { role_id: 6, attribute: 2 }",
            "SceCommandAverageLv { role_id: 1, offset: -2 }",
            "SceCommandFullTeamAtt",
            "SceCommandFavorAdd { role_id: 1, amount: -2 }",
            "SceCommandAddItem { item_id: 6123, count: 3 }",
            "SceCommandRemoveItem { item_id: 6123 }",
            "SceCommandHaveItem { item_id: 6123 }",
        ] {
            assert_eq!(context.get_next_cmd().unwrap().debug(), expected);
        }
        assert!(context.get_next_cmd().is_none());
    }
}

#[cfg(test)]
mod mechanism_tests {
    use super::*;
    use crate::openpal3::loaders::sce_loader::{SceProc, SceProcHeader};

    #[test]
    fn trigger_and_get_switch_decode_reversed_arguments_without_losing_alignment() {
        let mut inst = vec![];
        inst.extend_from_slice(&158u16.to_le_bytes());
        inst.extend_from_slice(&0u16.to_le_bytes());
        inst.extend_from_slice(&5i32.to_le_bytes());
        inst.extend_from_slice(&124u16.to_le_bytes());
        inst.extend_from_slice(&0u16.to_le_bytes());
        inst.extend_from_slice(&8i32.to_le_bytes());
        inst.extend_from_slice(&126u16.to_le_bytes());
        inst.extend_from_slice(&4u16.to_le_bytes());
        inst.extend_from_slice(&3i16.to_le_bytes());
        inst.extend_from_slice(&9i32.to_le_bytes());
        inst.extend_from_slice(&3u16.to_le_bytes());
        inst.extend_from_slice(b"D1\0");
        let sce = Rc::new(SceFile {
            proc_num: 1,
            proc_headers: vec![SceProcHeader {
                id: 500,
                offset: 0,
                name: "test".into(),
            }],
            procs: HashMap::from([(
                500,
                SceProc {
                    id: 500,
                    name: "test".into(),
                    local_vars: vec![],
                    inst,
                },
            )]),
        });
        let mut context = SceProcContext::new_from_id(sce, 500);
        assert_eq!(
            context.get_next_cmd().unwrap().debug(),
            "SceCommandObjNotLoad { id: 5 }"
        );
        assert_eq!(
            context.get_next_cmd().unwrap().debug(),
            "SceCommandTrigger { id: 8 }"
        );
        assert_eq!(
            context.get_next_cmd().unwrap().debug(),
            "SceCommandGetSwitch { sub_scene: \"D1\", id: 9, var: 3 }"
        );
        assert!(context.get_next_cmd().is_none());
    }
}

#[derive(Default)]
struct ScriptTask {
    stack: Vec<SceProcContext>,
    waits: Vec<Box<dyn SceCommand>>,
}

pub struct SceExecutionContext {
    sce: Rc<SceFile>,
    sce_name: String,
    tasks: Vec<ScriptTask>,
    current: usize,
    options: Option<SceExecutionOptions>,
    // Desktop story tests decode every instruction but can omit field presentation.
    #[cfg(test)]
    pub(crate) command_filter: Option<Box<dyn FnMut(u16, &dyn SceCommand) -> bool>>,
}

impl SceExecutionContext {
    pub fn new(sce: Rc<SceFile>, sce_name: String, options: Option<SceExecutionOptions>) -> Self {
        Self {
            sce,
            sce_name,
            tasks: vec![ScriptTask::default()],
            current: 0,
            options,
            #[cfg(test)]
            command_filter: None,
        }
    }

    fn task(&self) -> &ScriptTask {
        &self.tasks[self.current]
    }

    fn task_mut(&mut self) -> &mut ScriptTask {
        &mut self.tasks[self.current]
    }

    fn waits(&self) -> impl Iterator<Item = &dyn SceCommand> {
        self.tasks
            .iter()
            .flat_map(|task| &task.waits)
            .map(Box::as_ref)
    }

    pub(super) fn submit(&mut self, id: u32, global: &mut GlobalState) {
        if id == 0 || !self.has_proc(id) {
            warn!("Cannot submit procedure {} in {}", id, self.sce_name);
            return;
        }
        let mut context = SceProcContext::new_from_id(self.sce.clone(), id);
        context.source_name.clone_from(&self.sce_name);
        self.tasks.push(ScriptTask {
            stack: vec![context],
            waits: vec![],
        });
        self.proc_begin(id, global);
    }

    pub fn set_sce(&mut self, sce: Rc<SceFile>, sce_name: String) {
        self.sce = sce;
        self.sce_name = sce_name;
    }

    pub(crate) fn has_proc(&self, proc_id: u32) -> bool {
        self.sce.procs.contains_key(&proc_id)
            && self
                .sce
                .proc_headers
                .iter()
                .any(|header| header.id == proc_id)
    }

    pub(crate) fn proc_id_by_name(&self, name: &str) -> Option<u32> {
        self.sce
            .proc_headers
            .iter()
            .find(|header| {
                header.name.eq_ignore_ascii_case(name) && self.sce.procs.contains_key(&header.id)
            })
            .map(|header| header.id)
    }

    pub fn call_proc(&mut self, proc_id: u32, global_state: &mut GlobalState) {
        if !self.has_proc(proc_id) {
            warn!("Cannot call missing procedure {} in {}", proc_id, self.sce_name);
            return;
        }
        let mut context = SceProcContext::new_from_id(self.sce.clone(), proc_id);
        context.source_name.clone_from(&self.sce_name);
        self.task_mut().stack.push(context);
        self.proc_begin(proc_id, global_state);
    }

    // BigMap.sce is a caller, not the current area's module. Keep the
    // latter intact for entry procedures, same-pack travel, and cancel.
    pub(super) fn start_world_route(
        &mut self, script: Rc<SceFile>, id: u32, global: &mut GlobalState,
    ) {
        let mut ctx = SceProcContext::new_from_id(script, id);
        ctx.source_name = "BigMap".into();
        self.task_mut().stack.push(ctx);
        if let Some(options) = &self.options {
            for hook in &options.proc_hooks {
                hook.proc_begin("BigMap", id, global);
            }
        }
    }

    pub fn try_call_proc_by_name(&mut self, proc_name: &str, global_state: &mut GlobalState) {
        let context = SceProcContext::new_from_name(self.sce.clone(), proc_name);
        if let Some(mut c) = context {
            c.source_name.clone_from(&self.sce_name);
            self.proc_begin(c.proc_id, global_state);
            self.task_mut().stack.push(c);
        }
    }

    pub fn jump_to(&mut self, addr: u32) {
        self.task_mut().stack.last_mut().unwrap().jump_to(addr);
    }

    pub fn set_local(&mut self, var: i16, value: i32) {
        self.task_mut()
            .stack
            .last_mut()
            .unwrap()
            .set_local(var, value);
    }

    pub fn get_local(&mut self, var: i16) -> Option<i32> {
        self.task_mut().stack.last_mut().unwrap().get_local(var)
    }

    pub fn current_proc_context_mut(&mut self) -> &mut SceProcContext {
        self.task_mut().stack.last_mut().unwrap()
    }

    /// Whether any SCE task still has a procedure.
    pub fn is_running(&self) -> bool {
        self.tasks.iter().any(|t| !t.stack.is_empty())
    }

    // Op 127 returns to the Q17 frame before the concurrently submitted
    // arrival has walked off the ship. The destination owns that walk.
    pub(super) fn landing_owns_input(&self) -> bool {
        self.task().stack.last().is_some_and(|p| {
            p.source_name.eq_ignore_ascii_case("q17")
                && matches!(p.proc_id, 1004 | 1006)
                && self.tasks.iter().any(|task| {
                    task.stack.iter().any(|arrival| {
                        arrival.proc_id == 1601
                            && arrival.source_name.eq_ignore_ascii_case(&self.sce_name)
                            && (self.sce_name.eq_ignore_ascii_case("q03")
                                || self.sce_name.eq_ignore_ascii_case("m06"))
                    })
                })
        })
    }

    /// Name of the SCE module currently being executed (e.g. `"q01"`,
    /// `"init"`). Stable across the whole script's lifetime; flipped by
    /// [`Self::set_sce`] when the engine switches scenes.
    pub fn sce_name(&self) -> &str {
        &self.sce_name
    }

    /// Numeric id of the proc on top of the call stack, when one is
    /// running. Used by the agent server snapshot to surface the
    /// "currently executing script function" the same way PAL4's
    /// `current_script_fn` does for AngelScript.
    pub fn current_proc_id(&self) -> Option<u32> {
        self.task().stack.last().map(|p| p.proc_id())
    }

    pub(super) fn current_run_mode(&self) -> i32 {
        self.task().stack.last().map_or(1, |p| p.run_mode)
    }

    /// Name of the proc on top of the call stack, when one is running.
    /// Resolved against the loaded `SceFile`'s header table.
    pub fn current_proc_name(&self) -> Option<String> {
        let context = self.task().stack.last()?;
        context
            .sce
            .proc_headers
            .iter()
            .find(|h| h.id == context.proc_id)
            .map(|h| h.name.clone())
    }

    pub(super) fn resume_after_call(&mut self, command: Box<dyn SceCommand>) {
        self.current_proc_context_mut().continuation = Some(command);
    }

    pub fn get_next_cmd(&mut self, global_state: &mut GlobalState) -> Option<Box<dyn SceCommand>> {
        while let Some(p) = self.task_mut().stack.last_mut() {
            if let Some(command) = p.continuation.take() {
                return Some(command);
            }
            let p = self.task().stack.last()?;
            if p.proc_completed() {
                debug!("Sce proc {} completed", p.proc_id);
                self.proc_end(p, global_state);
                self.task_mut().stack.pop();
            } else {
                break;
            }
        }

        let p = self.tasks[self.current].stack.last_mut()?;
        #[cfg(test)]
        let start = p.program_counter;
        let command = p.next_for_execution()?;
        #[cfg(test)]
        if command.loads_scene() && let Some(options) = &self.options {
            for hook in &options.proc_hooks {
                hook.scene_load(&p.source_name, p.proc_id, start);
            }
        }
        #[cfg(test)]
        if let Some(filter) = self.command_filter.as_mut() {
            let code = &p.sce.procs[&p.proc_id].inst;
            let opcode = u16::from_le_bytes([code[start], code[start + 1]]);
            if !filter(opcode, command.as_ref()) {
                return Some(Box::new(SceCommandIdle::new(0.)));
            }
        }
        Some(command)
    }

    fn proc_begin(&self, proc_id: u32, global_state: &mut GlobalState) {
        if let Some(options) = &self.options {
            for hook in &options.proc_hooks {
                hook.proc_begin(&self.sce_name, proc_id, global_state)
            }
        }
    }

    fn proc_end(&self, proc: &SceProcContext, global_state: &mut GlobalState) {
        if let Some(options) = &self.options {
            for hook in &options.proc_hooks {
                hook.proc_end(&proc.source_name, proc.proc_id, global_state)
            }
        }
    }
}

#[cfg(test)]
#[path = "arrival_tests.rs"]
mod arrival_tests;

#[cfg(test)]
#[path = "lesson_tests.rs"]
mod lesson_tests;
