//! Cooperative Vita loading. The future yields only between owned resources.
//! There is no executor, worker thread or live UI reference between frames.
use super::*;
use std::{
    cell::Cell,
    future::{Future, poll_fn},
    pin::Pin,
    task::{Context as TaskContext, Poll, Waker},
    time::{Duration, Instant},
};

pub(super) type Task = Pin<Box<dyn Future<Output = Result<ActiveTrial>>>>;

pub(super) fn poll(task: &mut Task) -> Poll<Result<ActiveTrial>> {
    task.as_mut().poll(&mut TaskContext::from_waker(Waker::noop()))
}

#[derive(Clone)]
pub(super) struct Progress(Rc<Cell<(f32, &'static str)>>);

impl Default for Progress {
    fn default() -> Self {
        Self(Rc::new(Cell::new((0., "config"))))
    }
}

impl Progress {
    pub(super) async fn step(&self, amount: f32, next: &'static str) {
        self.0.set((amount, next));
        let mut first = true;
        poll_fn(|_| {
            if std::mem::take(&mut first) { Poll::Pending } else { Poll::Ready(()) }
        }).await;
    }
}

pub(super) struct EntryTiming {
    pub started: Instant,
    pub work: Duration,
    pub slices: u32,
    pub peak: Duration,
    pub phase: &'static str,
}

impl EntryTiming {
    pub fn record(&mut self, phase: &'static str, elapsed: Duration) {
        self.work += elapsed;
        self.slices += 1;
        if elapsed > self.peak {
            self.peak = elapsed;
            self.phase = phase;
        }
    }
}

pub(super) struct Entry {
    id: BattleId,
    scene: ComRc<IScene>,
    was_active: bool,
    was_visible: bool,
    progress: Progress,
    task: Task,
    ready: Option<ActiveTrial>,
    sounds: VecDeque<String>,
    sound_count: usize,
    timing: Option<EntryTiming>,
}

impl Drop for Entry {
    fn drop(&mut self) {
        // Also covers failed loads, cancelled map encounters and title returns.
        self.scene.set_active(self.was_active);
        self.scene.inner::<radiance::scene::CoreScene>().set_visible(self.was_visible);
    }
}

impl Entry {
    fn advance(&mut self, state: &mut GlobalState, staged: bool) -> Result<bool> {
        let start = Instant::now();
        loop {
            let step = Instant::now();
            let phase = self.progress.0.get().1;
            if self.ready.is_none() {
                if let Poll::Ready(result) = poll(&mut self.task) {
                    let trial = result?;
                    self.sounds = trial.hit_sounds();
                    self.sound_count = self.sounds.len();
                    self.progress.0.set((0.82, "audio"));
                    self.ready = Some(trial);
                }
            } else if let Some(name) = self.sounds.pop_front() {
                state.prepare_combat_hit_sound(&name);
                let remaining = self.sounds.len() as f32 / self.sound_count as f32;
                self.progress.0.set((0.97 - 0.15 * remaining, "audio"));
            } else {
                return Ok(true);
            }
            self.timing.as_mut().unwrap().record(phase, step.elapsed());
            // A single resource is indivisible. Yield before starting another
            // expensive operation, not after a fixed number of frames.
            if staged && start.elapsed() >= Duration::from_millis(12) {
                return Ok(false);
            }
        }
    }
}

impl StoryBattleTrial {
    pub(crate) fn loading_progress(&self) -> Option<f32> {
        self.loading.as_ref().map(|entry| entry.progress.0.get().0)
    }

    pub(super) fn load_entry(
        &mut self,
        state: &mut GlobalState,
        scenes: &ComRc<ISceneManager>,
        ui: &Ui,
        request: StoryBattleRequest,
    ) -> Result<Option<(ActiveTrial, EntryTiming)>> {
        #[cfg(not(test))]
        let staged = cfg!(target_os = "vita");
        #[cfg(test)]
        let staged = self.staged;

        if let Some(entry) = &self.loading {
            if entry.id != request.id
                || !scenes.scene().is_some_and(|s| std::ptr::eq(&*s, &*entry.scene))
            {
                self.loading.take();
                bail!("Scene or encounter changed during battle preparation");
            }
        } else {
            let started = Instant::now();
            let scene = scenes.scene().context("Missing adventure scene")?;
            let progress = Progress::default();
            let task = ActiveTrial::prepare_steps(state, scenes, ui, request, progress.clone())?;
            let mut timing = EntryTiming {
                started,
                work: Duration::ZERO,
                slices: 0,
                peak: Duration::ZERO,
                phase: "setup",
            };
            timing.record("setup", started.elapsed());
            let entry = Box::new(Entry {
                id: request.id,
                was_active: scene.is_active(),
                was_visible: scene.visible(),
                scene,
                progress,
                task,
                ready: None,
                sounds: VecDeque::new(),
                sound_count: 0,
                timing: Some(timing),
            });
            if staged {
                entry.scene.set_active(false);
                entry.scene.inner::<radiance::scene::CoreScene>().set_visible(false);
            }
            self.loading = Some(entry);
            if staged {
                // Present the existing PAL3 loading screen before arena I/O.
                return Ok(None);
            }
        }
        let mut entry = self.loading.take().unwrap();
        if !entry.advance(state, staged)? {
            self.loading = Some(entry);
            return Ok(None);
        }
        Ok(Some((entry.ready.take().unwrap(), entry.timing.take().unwrap())))
    }
}
