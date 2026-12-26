//! What the screen asks of the session, and how it waits for the answer.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};

use kael_backend::infrastructure::mcp_list::Provider;
use kael_backend::infrastructure::plugin_add::{Found, Marketplaces, Offer, Stop, ToAdd, ToUpdate};
use kael_backend::infrastructure::plugin_list::Listed;

use super::Shelf;

/// Something that is asked and answered later. Whatever still works on it is stopped once nobody
/// waits for it any more, unless it `goes_on`.
pub struct Job<T> {
    answer: Receiver<T>,
    stop: Stop,
    goes_on: bool,
}

/// How far a [`Job`] is that isn't answered yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AtWork {
    GoesOn,
    CanStop,
    Stopping,
}

impl<T: Send + 'static> Job<T> {
    /// Answer with what `work` comes to, without holding up the screen.
    pub fn new(work: impl FnOnce(&Stop) -> T + Send + 'static) -> Self {
        let (tell, answer) = std::sync::mpsc::channel();
        let stop = Stop::default();
        let stopped = stop.clone();
        std::thread::spawn(move || drop(tell.send(work(&stopped))));
        Self { answer, stop, goes_on: false }
    }

    pub fn that_goes_on(mut self) -> Self {
        self.goes_on = true;
        self
    }

    /// The answer, once it is there; an inner `None` when there will be none.
    pub(super) fn take(job: &mut Option<Self>) -> Option<Option<T>> {
        let answer = match job.as_ref()?.answer.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
            Ok(answer) => Some(answer),
        };
        *job = None;
        Some(answer)
    }
}

impl<T> Job<T> {
    /// Have it stop, unless it goes on whatever happens; whether it does stop.
    pub(super) fn stop(&self) -> bool {
        if !self.goes_on {
            self.stop.store(true, Ordering::Relaxed);
        }
        !self.goes_on
    }

    pub(super) fn at_work(&self) -> AtWork {
        match () {
            () if self.goes_on => AtWork::GoesOn,
            () if self.stop.load(Ordering::Relaxed) => AtWork::Stopping,
            () => AtWork::CanStop,
        }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the screen asks of the session.
pub trait PluginHost: Send {
    /// Keep the person's yes to `plugin` as it is shown, or take back the ones they gave it.
    fn answer(&self, plugin: &Listed, answer: Answer) -> Job<Said>;
    /// Why no plugin can be looked for (local-only privacy).
    fn closed(&self) -> Option<String>;
    /// Why there is no newer version of `plugin` to look for, in `only` those AIs where some are named.
    fn why_no_update(&self, plugin: &Listed, only: &[Provider]) -> Option<String>;
    fn marketplaces(&self) -> Job<Marketplaces>;
    /// What is in the place that the person typed. `have`: the plugins there are.
    fn look_in(&self, place: &str, have: &[Listed]) -> Job<Result<Found, String>>;
    fn read(&self, offer: &Offer, have: &[Listed]) -> Job<Result<ToAdd, String>>;
    /// The plugin that an AI calls `id`, from its marketplace.
    fn read_again(&self, id: &str, have: &[Listed]) -> Job<Result<ToAdd, String>>;
    fn add(&self, plugin: &ToAdd, to: &[Provider]) -> Job<Said>;
    fn delete(&self, plugin: &Listed, from: &[Provider]) -> Job<Said>;
    /// The newest version of `plugin`. `id`: what the person called it, when that is what an AI does.
    fn newest(&self, plugin: &Listed, id: Option<&str>, have: &[Listed]) -> Job<Result<ToUpdate, String>>;
    fn update(&self, newest: &ToUpdate, of: &[Provider]) -> Job<Said>;
    fn turn(&self, plugin: &Listed, wanted: &[(Provider, bool)]) -> Job<Said>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    TakeBack,
}

/// What came of it: a line for the page, or why it is missing, and the plugins as they are now.
pub struct Said {
    pub shelf: Shelf,
    pub line: Result<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn work_that_nobody_waits_for_is_stopped_unless_it_goes_on() {
        let is_stopped = |goes_on: bool| {
            let (tell, told) = std::sync::mpsc::channel();
            let job = Job::new(move |stop| {
                let until = std::time::Instant::now() + Duration::from_millis(if goes_on { 200 } else { 9000 });
                while !stop.load(Ordering::Relaxed) && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let _ = tell.send(stop.load(Ordering::Relaxed));
            });
            drop(if goes_on { job.that_goes_on() } else { job });
            told.recv_timeout(Duration::from_secs(10)).unwrap()
        };
        assert_eq!((is_stopped(false), is_stopped(true)), (true, false));
    }
}
