//! Background thread that plays the active scenario in step with the screen.

use crate::hub::{EventSink, HubEvent};
use flowaxis_core::live::LiveSim;
use flowaxis_core::{Calendar, Scenario};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_millis(33);
/// Computing time allowed per frame, so that one core is never saturated.
const BUDGET: Duration = Duration::from_millis(20);
/// The same while going to an instant, when speed matters more.
const GO_BUDGET: Duration = Duration::from_millis(30);
/// Limit for catching up after the model changes during playback.
const CATCH_UP: Duration = Duration::from_millis(400);

/// Everything needed to rebuild the simulated model.
pub struct LiveModel {
    pub scenario: Scenario,
    pub calendar: Calendar,
    pub seed: u64,
    pub warmup_sec: f64,
    /// Seconds in the display unit: speed x1 plays one unit per second.
    pub unit_sec: f64,
}

pub enum LiveCommand {
    /// Loads a model; `restart` returns to time zero, otherwise the new model
    /// is replayed up to the current instant with the same random streams.
    Load { model: Box<LiveModel>, restart: bool },
    /// Forgets the model: nothing is open.
    Unload,
    Play,
    Pause,
    Step,
    Reset,
    /// Multiplier of the playback speed; zero means as fast as possible.
    Speed(f64),
    /// Simulates as fast as possible up to an instant and pauses there. An
    /// instant that has already passed starts again from zero.
    Until(f64),
    /// Follows an entity by its identifier, or none.
    Follow(Option<u32>),
    Stop,
}

/// Playback position, readable from any thread.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize)]
pub struct LiveStatus {
    pub playing: bool,
    pub speed: f64,
    pub time_sec: f64,
    pub ready: bool,
}

pub struct LivePlayer {
    tx: Mutex<Sender<LiveCommand>>,
    status: Arc<Mutex<LiveStatus>>,
}

impl LivePlayer {
    pub fn spawn(sink: Arc<dyn EventSink>) -> Self {
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(LiveStatus { speed: 5.0, ..Default::default() }));
        let shared = status.clone();
        let _ = std::thread::Builder::new().name("live".into()).spawn(move || {
            Worker { sink, status: shared, model: None, sim: None, epoch: 0, playing: false, speed: 5.0, until: None }.run(&rx);
        });
        Self { tx: Mutex::new(tx), status }
    }
    pub fn send(&self, c: LiveCommand) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(c);
        }
    }
    pub fn status(&self) -> LiveStatus {
        self.status.lock().map(|s| *s).unwrap_or_default()
    }
}

impl Drop for LivePlayer {
    fn drop(&mut self) {
        self.send(LiveCommand::Stop);
    }
}

struct Worker {
    sink: Arc<dyn EventSink>,
    status: Arc<Mutex<LiveStatus>>,
    model: Option<LiveModel>,
    sim: Option<LiveSim>,
    epoch: u32,
    playing: bool,
    speed: f64,
    until: Option<f64>,
}

impl Worker {
    fn run(mut self, rx: &Receiver<LiveCommand>) {
        let mut next = Instant::now();
        loop {
            // While paused the thread sleeps and uses no processor time.
            let cmd = if self.playing {
                match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };
            match cmd {
                Some(LiveCommand::Stop) => return,
                Some(c) => {
                    self.apply(c);
                    if !self.playing {
                        self.publish();
                    }
                }
                None => {
                    next = Instant::now() + FRAME;
                    self.tick();
                    self.publish();
                }
            }
        }
    }

    fn apply(&mut self, c: LiveCommand) {
        match c {
            LiveCommand::Load { model, restart } => {
                let time = self.sim.as_ref().filter(|_| !restart).map_or(0.0, LiveSim::time);
                self.model = Some(*model);
                self.until = self.until.filter(|_| !restart);
                self.build(time);
            }
            LiveCommand::Unload => {
                (self.model, self.sim, self.playing, self.until) = (None, None, false, None);
            }
            LiveCommand::Play => self.playing = self.sim.is_some(),
            LiveCommand::Pause => (self.playing, self.until) = (false, None),
            LiveCommand::Step => {
                (self.playing, self.until) = (false, None);
                if let Some(s) = &mut self.sim {
                    s.step_event();
                }
            }
            LiveCommand::Reset => {
                (self.playing, self.until) = (false, None);
                self.build(0.0);
            }
            LiveCommand::Speed(s) => (self.speed, self.until) = (s, None),
            LiveCommand::Until(t) => {
                if self.sim.as_ref().is_some_and(|s| s.time() > t) {
                    self.build(0.0);
                }
                self.playing = self.sim.is_some();
                self.until = self.playing.then_some(t);
            }
            LiveCommand::Follow(id) => {
                if let Some(s) = &mut self.sim {
                    s.follow(id);
                }
            }
            LiveCommand::Stop => {}
        }
    }

    fn build(&mut self, time: f64) {
        let Some(m) = &self.model else { return };
        self.epoch += 1;
        match LiveSim::new(&m.scenario, &m.calendar, m.seed, m.warmup_sec, 20.0 * m.unit_sec, self.epoch) {
            Ok(mut s) => {
                self.sink.emit(HubEvent::LiveIndex(s.index().clone()));
                if time > 0.0 {
                    s.advance(time, CATCH_UP);
                    // Movements during the replay are not worth animating.
                    s.frame(false, 0.0);
                }
                self.sim = Some(s);
            }
            Err(reason) => {
                self.sim = None;
                self.playing = false;
                self.sink.emit(HubEvent::LiveUnavailable { reason });
            }
        }
    }

    fn tick(&mut self) {
        let (Some(s), Some(m)) = (&mut self.sim, &self.model) else { return };
        if let Some(t) = self.until {
            if s.advance(t - s.time(), GO_BUDGET) {
                (self.playing, self.until) = (false, None);
            }
        } else if self.speed > 0.0 {
            s.advance(self.speed * m.unit_sec * FRAME.as_secs_f64(), BUDGET);
        } else {
            s.advance_max(BUDGET);
        }
    }

    fn publish(&mut self) {
        let mut status = LiveStatus { playing: self.playing, speed: self.speed, time_sec: 0.0, ready: false };
        if let Some(s) = &mut self.sim {
            let mut f = s.frame(self.playing, self.speed);
            f.until = self.until;
            if f.unstable || f.deadlock.is_some() {
                (self.playing, self.until) = (false, None);
            }
            (status.time_sec, status.ready) = (f.time, true);
            self.sink.emit(HubEvent::LiveFrame(Box::new(f)));
        }
        if let Ok(mut g) = self.status.lock() {
            *g = status;
        }
    }
}
