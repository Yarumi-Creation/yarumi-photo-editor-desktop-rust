//! Work off the window's thread. "Jobs" are visible, can be cancelled and all run; "quiet" work keeps something up
//! to date, runs once at a time per name and is repeated when things changed meanwhile.

use crate::state::{App, with};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

#[derive(Default)]
pub struct Progress {
    pub stop: AtomicBool,
    value: AtomicU32,
}
impl Progress {
    pub fn set(&self, v: f32) {
        self.value.store((v * 1000.0) as u32, Relaxed);
    }
    pub fn get(&self) -> f32 {
        self.value.load(Relaxed) as f32 / 1000.0
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Relaxed)
    }
}

pub struct Job {
    pub id: u64,
    pub name: String,
    pub progress: Arc<Progress>,
}

/// Run `f` and turn a panic into a message, so one bad file cannot take the program down.
pub fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|e| {
        let m = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
        format!("Internal error: {}", m.unwrap_or_default())
    })
}

impl App {
    pub fn job<T: Send + 'static>(
        &mut self,
        name: impl Into<String>,
        run: impl FnOnce(&Progress) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut App, T) + Send + 'static,
    ) {
        self.job_ids += 1;
        let (id, progress) = (self.job_ids, Arc::new(Progress::default()));
        self.jobs.push(Job {
            id,
            name: name.into(),
            progress: progress.clone(),
        });
        self.show_jobs();
        std::thread::spawn(move || {
            let r = guarded(|| run(&progress)).and_then(|r| r);
            let stopped = progress.stopped();
            let _ = slint::invoke_from_event_loop(move || {
                with(move |a| {
                    a.jobs.retain(|j| j.id != id);
                    a.show_jobs();
                    match r {
                        Ok(v) => done(a, v),
                        Err(_) if stopped => a.say("Stopped"),
                        Err(e) => a.fail(&e),
                    }
                })
            });
        });
    }

    /// Returns false when that work is already running; it will then be repeated afterwards.
    pub fn quiet<T: Send + 'static>(
        &mut self,
        key: &'static str,
        run: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut App, T) + Send + 'static,
    ) {
        if !self.running.insert(key) {
            self.again.insert(key);
            return;
        }
        std::thread::spawn(move || {
            let r = guarded(run);
            let _ = slint::invoke_from_event_loop(move || {
                with(move |a| {
                    a.running.remove(key);
                    match r {
                        Ok(v) => done(a, v),
                        Err(e) => a.fail(&e),
                    }
                    if a.again.remove(key) {
                        a.repeat(key);
                    }
                })
            });
        });
    }

    pub fn show_jobs(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = slint::ComponentHandle::global::<yarumi_ui::App>(&ui);
        g.set_busy(!self.jobs.is_empty());
        if let Some(j) = self.jobs.last() {
            let more = if self.jobs.len() > 1 {
                format!(" (+{})", self.jobs.len() - 1)
            } else {
                String::new()
            };
            g.set_job(format!("{}{more}", j.name).into());
            g.set_job_progress(j.progress.get());
        }
    }
    pub fn cancel_job(&mut self) {
        if let Some(j) = self.jobs.last() {
            j.progress.stop.store(true, Relaxed);
        }
    }
}
