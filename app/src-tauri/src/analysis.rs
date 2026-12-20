// SPDX-License-Identifier: GPL-3.0-or-later
//! What follows a scan (K-5.1, K-5.2): once a Location's enrich pass is done, the hash pass and
//! the detectors run, as jobs on the scans' scheduler. Requests are gathered until none came for
//! [`DEBOUNCE`] (Locations that finish close together make one run); then one driver thread runs
//! the hash pass, a slice per job at `Priority::Hash`, and one detector run scoped to the
//! Locations that changed (`detect_in`; duplicates always look at every online Location). One
//! run at a time; requests made meanwhile wait for the next. The scan controls pause, resume and
//! cancel it. The UI hears [`DetectorsProgress`] while it runs and [`DetectorsFinished`] after.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use kipple_core::location::LocationId;
use kipple_engine::detect::{DetectConfig, DetectPorts, DetectSummary, detect_in};
use kipple_engine::hash::{HashPorts, HashSummary, hash_slice, readable_scope};
use kipple_engine::jobs::{JobContext, JobError, JobId, JobSpec, Priority, Scheduler};
use kipple_engine::scan::Control;
use kipple_index::{IndexDb, StateDb};
use kipple_platform::{Directories, InstalledApps, Placeholders, Volumes};
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::locations::now;

/// How long requests are gathered before a run starts.
pub const DEBOUNCE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum AnalysisPhase {
    /// Nothing to do.
    #[default]
    Idle,
    /// A run is asked for and starts soon.
    Waiting,
    /// Reading files that may be duplicates.
    Hashing,
    /// Running the detectors.
    Detecting,
}

/// Sent when the hash pass or the detectors move on. `done`/`total`: size groups hashed (no
/// total), or detectors done of all.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct DetectorsProgress {
    pub phase: AnalysisPhase,
    pub done: f64,
    pub total: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum AnalysisOutcome {
    Done,
    Cancelled,
    Failed,
}

/// Sent when a run ends: on `done` the candidates changed and the cleanup lists refetch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type, tauri_specta::Event)]
pub struct DetectorsFinished {
    pub outcome: AnalysisOutcome,
    /// Why it failed, as a code (`detect_index_failed`, `hash_index_failed`…).
    pub failure: Option<String>,
}

/// What the driver tells the UI.
#[derive(Debug, Clone, PartialEq)]
pub enum AnalysisEvent {
    Progress(DetectorsProgress),
    Finished(DetectorsFinished),
}

/// Which Locations a run covers.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Scope {
    All,
    Some(BTreeSet<LocationId>),
}

impl Scope {
    fn add(self, more: Option<LocationId>) -> Self {
        match (self, more) {
            (Self::Some(mut ids), Some(id)) => {
                ids.insert(id);
                Self::Some(ids)
            }
            _ => Self::All,
        }
    }
}

#[derive(Debug, Default)]
struct Book {
    pending: Option<Scope>,
    /// When the last request came: a run starts [`DEBOUNCE`] after it.
    last_request: Option<Instant>,
    /// The hash slice or detector run on the scheduler, if any.
    job: Option<JobId>,
    progress: DetectorsProgress,
    /// A run is going on (between its jobs too).
    running: bool,
    /// The run going on was cancelled: it submits no more jobs.
    cancelled: bool,
    paused: bool,
    shutdown: bool,
}

/// What the driver needs from its surroundings (the app, or a test).
pub struct AnalysisSetup {
    pub index: PathBuf,
    /// For the marks the detectors apply.
    pub state: PathBuf,
    pub volumes: Arc<dyn Volumes>,
    pub directories: Arc<dyn Directories>,
    pub placeholders: Arc<dyn Placeholders>,
    pub installed: Arc<dyn InstalledApps>,
    /// Read at the start of each run: the user's thresholds and keep rule.
    pub config: Box<dyn Fn() -> DetectConfig + Send + Sync>,
    pub debounce: Duration,
    /// Called on the driver thread.
    pub emit: Box<dyn Fn(AnalysisEvent) + Send + Sync>,
}

struct Inner {
    setup: AnalysisSetup,
    book: Mutex<Book>,
    wake: Condvar,
    scheduler: OnceLock<Weak<Scheduler>>,
}

/// A handle on the driver: cheap to clone. The thread ends when the last [`AnalysisDriver`]
/// guard is dropped.
#[derive(Clone)]
pub struct Analysis {
    inner: Arc<Inner>,
}

/// Owned by whoever owns the scheduler: dropping it stops the driver thread.
pub struct AnalysisDriver {
    analysis: Analysis,
}

impl Drop for AnalysisDriver {
    fn drop(&mut self) {
        let mut book = self.analysis.inner.book();
        book.shutdown = true;
        if let (Some(job), Some(scheduler)) = (book.job, self.analysis.scheduler()) {
            scheduler.cancel(job);
        }
        drop(book);
        self.analysis.inner.wake.notify_all();
    }
}

impl std::fmt::Debug for Analysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Analysis").finish_non_exhaustive()
    }
}

impl std::fmt::Debug for AnalysisDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnalysisDriver").finish_non_exhaustive()
    }
}

/// Why a job didn't give a result: cancelled (`None`) or failed with a code.
type Stopped = Option<&'static str>;

impl Inner {
    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Analysis {
    /// Starts the driver thread; it submits its jobs to `scheduler`.
    pub fn start(
        setup: AnalysisSetup,
        scheduler: &Arc<Scheduler>,
    ) -> std::io::Result<(Self, AnalysisDriver)> {
        let inner = Arc::new(Inner {
            setup,
            book: Mutex::default(),
            wake: Condvar::new(),
            scheduler: OnceLock::new(),
        });
        let _ = inner.scheduler.set(Arc::downgrade(scheduler));
        let analysis = Self { inner };
        let driver = analysis.clone();
        std::thread::Builder::new()
            .name("kipple-analysis".into())
            .spawn(move || driver.drive())?;
        Ok((analysis.clone(), AnalysisDriver { analysis }))
    }

    fn scheduler(&self) -> Option<Arc<Scheduler>> {
        self.inner.scheduler.get().and_then(Weak::upgrade)
    }

    /// Asks for a run over `location` (a scan of it changed the index), or over every Location
    /// (`None`: settings or marks changed).
    pub fn request(&self, location: Option<LocationId>) {
        let mut book = self.inner.book();
        let scope = match book.pending.take() {
            Some(scope) => scope.add(location),
            None => match location {
                Some(id) => Scope::Some(BTreeSet::from([id])),
                None => Scope::All,
            },
        };
        book.pending = Some(scope);
        book.last_request = Some(Instant::now());
        if book.job.is_none() && book.progress.phase == AnalysisPhase::Idle {
            book.progress = DetectorsProgress {
                phase: AnalysisPhase::Waiting,
                ..DetectorsProgress::default()
            };
            let progress = book.progress.clone();
            drop(book);
            (self.inner.setup.emit)(AnalysisEvent::Progress(progress));
        }
        self.inner.wake.notify_all();
    }

    /// Where the analysis is now.
    pub fn status(&self) -> DetectorsProgress {
        self.inner.book().progress.clone()
    }

    pub fn pause(&self) {
        let mut book = self.inner.book();
        book.paused = true;
        if let (Some(job), Some(scheduler)) = (book.job, self.scheduler()) {
            scheduler.pause(job);
        }
    }

    pub fn resume(&self) {
        let mut book = self.inner.book();
        book.paused = false;
        if let (Some(job), Some(scheduler)) = (book.job, self.scheduler()) {
            scheduler.resume(job);
        }
    }

    /// Cancels the run, and the requests waiting for one.
    pub fn cancel(&self) {
        let mut book = self.inner.book();
        book.pending = None;
        book.cancelled = book.running;
        if let (Some(job), Some(scheduler)) = (book.job, self.scheduler()) {
            scheduler.cancel(job);
        }
        if !book.running && book.progress.phase == AnalysisPhase::Waiting {
            book.progress = DetectorsProgress::default();
            let progress = book.progress.clone();
            drop(book);
            (self.inner.setup.emit)(AnalysisEvent::Progress(progress));
        }
    }

    /// The driver thread: waits for requests, gathers them, runs.
    fn drive(&self) {
        while let Some(scope) = self.next_scope() {
            let finished = self.run(&scope);
            let mut book = self.inner.book();
            book.running = false;
            book.cancelled = false;
            book.progress = DetectorsProgress {
                phase: if book.pending.is_some() {
                    AnalysisPhase::Waiting
                } else {
                    AnalysisPhase::Idle
                },
                ..DetectorsProgress::default()
            };
            drop(book);
            (self.inner.setup.emit)(AnalysisEvent::Finished(finished));
        }
    }

    /// The next run's scope, once no request came for the debounce time; `None` at shutdown.
    fn next_scope(&self) -> Option<Scope> {
        let debounce = self.inner.setup.debounce;
        let mut book = self.inner.book();
        loop {
            if book.shutdown {
                return None;
            }
            match (&book.pending, book.last_request) {
                (Some(_), Some(at)) if at.elapsed() >= debounce => {
                    book.running = true;
                    return book.pending.take();
                }
                (Some(_), Some(at)) => {
                    let left = debounce.saturating_sub(at.elapsed());
                    book = self
                        .inner
                        .wake
                        .wait_timeout(book, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
                _ => {
                    book = self
                        .inner
                        .wake
                        .wait(book)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    fn set_progress(&self, progress: DetectorsProgress) {
        self.inner.book().progress = progress.clone();
        (self.inner.setup.emit)(AnalysisEvent::Progress(progress));
    }

    /// One run: the whole hash pass, then the detectors.
    fn run(&self, scope: &Scope) -> DetectorsFinished {
        let config = (self.inner.setup.config)();
        let result = self.hash_pass(&config).and_then(|()| {
            self.set_progress(DetectorsProgress {
                phase: AnalysisPhase::Detecting,
                done: 0.0,
                total: None,
            });
            let only: Option<Vec<LocationId>> = match scope {
                Scope::All => None,
                Scope::Some(ids) => Some(ids.iter().copied().collect()),
            };
            let analysis = self.clone();
            self.job(move |ctx| analysis.detect(&config, only.as_deref(), ctx))
        });
        match result {
            Ok(summary) => {
                tracing::info!(?summary, "detectors done");
                DetectorsFinished {
                    outcome: AnalysisOutcome::Done,
                    failure: None,
                }
            }
            Err(None) => DetectorsFinished {
                outcome: AnalysisOutcome::Cancelled,
                failure: None,
            },
            Err(Some(code)) => DetectorsFinished {
                outcome: AnalysisOutcome::Failed,
                failure: Some(code.to_string()),
            },
        }
    }

    /// Hash slices until the pass reaches the end, a job each.
    fn hash_pass(&self, config: &DetectConfig) -> Result<(), Stopped> {
        let min_size = config.thresholds.duplicate_min_bytes;
        let mut total = HashSummary::default();
        let mut from = None;
        loop {
            self.set_progress(DetectorsProgress {
                phase: AnalysisPhase::Hashing,
                done: total.sizes as f64,
                total: None,
            });
            let analysis = self.clone();
            let slice = self.job(move |ctx| analysis.hash(min_size, from, ctx))?;
            total += slice;
            match slice.next {
                Some(next) => from = Some(next),
                None => break,
            }
        }
        tracing::info!(summary = ?total, "hash pass done");
        Ok(())
    }

    fn hash(
        &self,
        min_size: u64,
        from: Option<u64>,
        ctx: &JobContext,
    ) -> Result<HashSummary, JobError> {
        let setup = &self.inner.setup;
        let mut index = IndexDb::open_for_scan(&setup.index).map_err(|e| {
            tracing::error!(error = %e, "hash: can't open index.db");
            JobError::Failed("hash_index_failed")
        })?;
        let ports = HashPorts {
            volumes: setup.volumes.as_ref(),
            placeholders: setup.placeholders.as_ref(),
        };
        let scope = readable_scope(&index, setup.volumes.as_ref())?;
        Ok(hash_slice(
            &scope,
            min_size,
            from,
            &mut index,
            &ports,
            ctx,
            now(),
        )?)
    }

    fn detect(
        &self,
        config: &DetectConfig,
        only: Option<&[LocationId]>,
        ctx: &JobContext,
    ) -> Result<DetectSummary, JobError> {
        let setup = &self.inner.setup;
        let mut index = IndexDb::open_for_scan(&setup.index).map_err(|e| {
            tracing::error!(error = %e, "detect: can't open index.db");
            JobError::Failed("detect_index_failed")
        })?;
        let mut state = StateDb::open(&setup.state).map_err(|e| {
            tracing::error!(error = %e, "detect: can't open state.db");
            JobError::Failed("detect_state_failed")
        })?;
        let ports = DetectPorts {
            volumes: setup.volumes.as_ref(),
            directories: setup.directories.as_ref(),
            installed: setup.installed.as_ref(),
        };
        let control = Reporting {
            ctx,
            analysis: self,
        };
        Ok(detect_in(
            &mut index,
            &mut state,
            &ports,
            config,
            &kipple_core::detect::DetectorId::ALL,
            only,
            &control,
            now(),
        )?)
    }

    /// Runs `work` as a job on the scheduler and waits for its result. Paused with the scans.
    fn job<T: Send + 'static>(
        &self,
        work: impl FnOnce(&JobContext) -> Result<T, JobError> + Send + 'static,
    ) -> Result<T, Stopped> {
        let scheduler = self.scheduler().ok_or(None)?;
        let (sent, result) = mpsc::channel();
        {
            let mut book = self.inner.book();
            if book.shutdown || book.cancelled {
                return Err(None);
            }
            let spec = JobSpec::new(Priority::Hash).paused(book.paused);
            let job = scheduler.submit(spec, move |ctx| match work(ctx) {
                Ok(value) => {
                    let _ = sent.send(Ok(value));
                    Ok(())
                }
                Err(e) => {
                    let _ = sent.send(Err(match e {
                        JobError::Cancelled => None,
                        JobError::Failed(code) => Some(code),
                    }));
                    Err(e)
                }
            });
            book.job = Some(job);
        }
        // A job cancelled before it started is dropped unrun: the channel closes.
        let outcome = result.recv().unwrap_or(Err(None));
        self.inner.book().job = None;
        outcome
    }
}

/// The job's control, and the detectors' progress for the UI.
struct Reporting<'a> {
    ctx: &'a JobContext,
    analysis: &'a Analysis,
}

impl Control for Reporting<'_> {
    fn checkpoint(&self) -> Result<(), JobError> {
        self.ctx.checkpoint()
    }

    fn progress(&self, done: u64, total: Option<u64>) {
        self.ctx.progress(done, total);
        self.analysis.set_progress(DetectorsProgress {
            phase: AnalysisPhase::Detecting,
            done: done as f64,
            total: total.map(|t| t as f64),
        });
    }
}
