//! Background jobs for the UI: run a closure on a thread, show its progress, take its result.
//! The GTK main loop polls the job every 100 ms while it runs (`watch`).

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gtk::glib;

use crate::core::Reporter;

struct State<T> {
    message: String,
    fraction: Option<f32>,
    /// Every message so far (newest last, capped), for jobs whose output the user may want to read.
    log: Vec<String>,
    /// Messages ever reported, including those dropped from `log`.
    logged: usize,
    result: Option<T>,
    finished: bool,
}

pub struct Task<T> {
    state: Arc<Mutex<State<T>>>,
    cancel: Arc<AtomicBool>,
}

/// Handed to the job; forwards progress to the UI.
pub struct Progress<T> {
    state: Arc<Mutex<State<T>>>,
    cancel: Arc<AtomicBool>,
}

impl<T: Send> Reporter for Progress<T> {
    fn report(&self, message: &str, fraction: Option<f32>) {
        if let Ok(mut s) = self.state.lock() {
            s.message = message.to_string();
            if s.log.len() >= 500 {
                s.log.remove(0);
            }
            s.log.push(message.to_string());
            s.logged += 1;
            if fraction.is_some() {
                s.fraction = fraction;
            }
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

impl<T: Send + 'static> Task<T> {
    pub fn spawn(job: impl FnOnce(&Progress<T>) -> T + Send + 'static) -> Self {
        let state = Arc::new(Mutex::new(State {
            message: tr!("Starting...").into(),
            fraction: None,
            log: Vec::new(),
            logged: 0,
            result: None,
            finished: false,
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Progress { state: state.clone(), cancel: cancel.clone() };
        std::thread::spawn(move || {
            let result = job(&progress);
            if let Ok(mut s) = progress.state.lock() {
                s.result = Some(result);
                s.finished = true;
            }
        });
        Task { state, cancel }
    }

    /// Current message and fraction (0..1) if known.
    pub fn progress(&self) -> (String, Option<f32>) {
        self.state.lock().map(|s| (s.message.clone(), s.fraction)).unwrap_or_default()
    }

    /// Messages reported after the first `seen`, and the new total to pass next time.
    pub fn log_since(&self, seen: usize) -> (Vec<String>, usize) {
        let Ok(s) = self.state.lock() else { return (Vec::new(), seen) };
        let first = s.logged - s.log.len();
        (s.log[seen.saturating_sub(first).min(s.log.len())..].to_vec(), s.logged)
    }

    /// The result, once. Returns None while running.
    pub fn take(&self) -> Option<T> {
        let mut s = self.state.lock().ok()?;
        if s.finished { s.result.take() } else { None }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Runs `job` on a thread. `tick` sees the running task every 100 ms (progress, log); `done`
/// gets the result on the main thread. The returned handle can cancel it.
pub fn run<T: Send + 'static>(
    job: impl FnOnce(&Progress<T>) -> T + Send + 'static,
    tick: impl Fn(&Task<T>) + 'static,
    done: impl FnOnce(T) + 'static,
) -> Rc<Task<T>> {
    let task = Rc::new(Task::spawn(job));
    let t = task.clone();
    let mut done = Some(done);
    tick(&t);
    glib::timeout_add_local(Duration::from_millis(100), move || {
        if let Some(r) = t.take() {
            if let Some(d) = done.take() {
                d(r);
            }
            return glib::ControlFlow::Break;
        }
        tick(&t);
        glib::ControlFlow::Continue
    });
    task
}
