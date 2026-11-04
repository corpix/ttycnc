use std::sync::Arc;
use std::time::Instant;

use crate::gcode::Program;

#[derive(Debug, Clone)]
pub struct Job {
    pub name: String,
    pub program: Arc<Program>,
    pub next: usize,
    pub acked: usize,
    pub errors: usize,
    pub started: Instant,
    pub drained: bool,
}

impl Job {
    pub fn new(name: String, program: Arc<Program>) -> Self {
        Self {
            name,
            program,
            next: 0,
            acked: 0,
            errors: 0,
            started: Instant::now(),
            drained: false,
        }
    }

    pub fn all_acked(&self) -> bool {
        self.acked >= self.program.lines.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldReason {
    User,
    Error { code: u16, source: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopPhase {
    WaitStill,
    WaitBanner,
}

#[derive(Debug, Clone)]
pub enum Run {
    Idle,
    Running(Job),
    Holding(Job, HoldReason),
    Stopping {
        phase: StopPhase,
        since: Instant,
        job: Option<Job>,
    },
}

impl Run {
    pub fn job(&self) -> Option<&Job> {
        match self {
            Self::Running(job) | Self::Holding(job, _) => Some(job),
            Self::Stopping { job, .. } => job.as_ref(),
            Self::Idle => None,
        }
    }

    pub fn job_mut(&mut self) -> Option<&mut Job> {
        match self {
            Self::Running(job) | Self::Holding(job, _) => Some(job),
            Self::Stopping { job, .. } => job.as_mut(),
            Self::Idle => None,
        }
    }

    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    pub fn start(&mut self, job: Job) -> bool {
        if !self.is_idle() {
            return false;
        }
        *self = Self::Running(job);
        true
    }

    pub fn hold(&mut self, reason: HoldReason) -> bool {
        match std::mem::replace(self, Self::Idle) {
            Self::Running(job) => {
                *self = Self::Holding(job, reason);
                true
            }
            other => {
                *self = other;
                false
            }
        }
    }

    pub fn resume(&mut self) -> bool {
        match std::mem::replace(self, Self::Idle) {
            Self::Holding(job, _) => {
                *self = Self::Running(job);
                true
            }
            other => {
                *self = other;
                false
            }
        }
    }

    pub fn stop(&mut self, phase: StopPhase) {
        let job = match std::mem::replace(self, Self::Idle) {
            Self::Running(job) | Self::Holding(job, _) => Some(job),
            Self::Stopping { job, .. } => job,
            Self::Idle => None,
        };
        *self = Self::Stopping {
            phase,
            since: Instant::now(),
            job,
        };
    }

    pub fn finish(&mut self) -> Option<Job> {
        match std::mem::replace(self, Self::Idle) {
            Self::Running(job) | Self::Holding(job, _) => Some(job),
            Self::Stopping { job, .. } => job,
            Self::Idle => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job::new("t".into(), Arc::new(Program::default()))
    }

    #[test]
    fn start_only_from_idle() {
        let mut run = Run::Idle;
        assert!(run.start(job()));
        assert!(!run.start(job()));
        assert!(run.hold(HoldReason::User));
        assert!(!run.start(job()));
        run.stop(StopPhase::WaitStill);
        assert!(!run.start(job()));
        assert!(run.finish().is_some());
        assert!(run.start(job()));
    }

    #[test]
    fn hold_and_resume() {
        let mut run = Run::Idle;
        assert!(!run.hold(HoldReason::User));
        assert!(!run.resume());
        run.start(job());
        assert!(!run.resume());
        assert!(run.hold(HoldReason::Error {
            code: 22,
            source: 3
        }));
        assert!(matches!(
            run,
            Run::Holding(
                _,
                HoldReason::Error {
                    code: 22,
                    source: 3
                }
            )
        ));
        assert!(run.resume());
        assert!(matches!(run, Run::Running(_)));
    }

    #[test]
    fn stop_keeps_the_job() {
        let mut run = Run::Idle;
        run.start(job());
        run.stop(StopPhase::WaitStill);
        assert!(run.job().is_some());
        run.stop(StopPhase::WaitBanner);
        assert!(matches!(
            run,
            Run::Stopping {
                phase: StopPhase::WaitBanner,
                job: Some(_),
                ..
            }
        ));
    }
}
