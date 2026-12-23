//! A thread that runs a module's slow work in the order it was asked, off the
//! app's thread and the window's.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::modules::{Answer, Failure, Settle};

type Job = Box<dyn FnOnce() + Send>;

pub struct Worker(Sender<Job>);

/// The jobs asked and not done, all workers together.
static PENDING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

fn pending() -> MutexGuard<'static, usize> {
    PENDING.0.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Worker {
    /// It ends once dropped, its last jobs done.
    pub fn new(name: &str) -> std::io::Result<Worker> {
        let (jobs, queue) = channel::<Job>();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                for job in queue {
                    job();
                    *pending() -= 1;
                    PENDING.1.notify_all();
                }
            })?;
        Ok(Worker(jobs))
    }

    /// Run `job` after those asked before, and settle its promise.
    pub fn run(&self, job: impl FnOnce() -> Answer + Send + 'static, settle: Settle) {
        let job = Box::new(move || {
            settle(catch_unwind(AssertUnwindSafe(job)).unwrap_or_else(|_| {
                Err(Failure::new("E_ORBIT_MODULE", "the native module panicked"))
            }));
        });
        *pending() += 1;
        if self.0.send(job).is_err() {
            *pending() -= 1;
        }
    }
}

/// Before the process exits: wait for what was asked, at most `limit`.
pub fn finish(limit: Duration) {
    let _ = PENDING
        .1
        .wait_timeout_while(pending(), limit, |pending| *pending > 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn runs_jobs_in_order_and_survives_a_panic() {
        let worker = Worker::new("test").unwrap();
        let (tell, told) = channel();
        for n in 0..4 {
            let tell = tell.clone();
            let job = move || {
                assert!(n != 1, "on purpose");
                Ok(json!(n))
            };
            worker.run(job, Box::new(move |answer| tell.send(answer).unwrap()));
        }
        drop(worker);
        finish(Duration::from_secs(5));
        let answers: Vec<_> = told.try_iter().collect();
        assert_eq!(answers.len(), 4);
        assert_eq!(answers[0], Ok(json!(0)));
        assert!(answers[1].is_err());
        assert_eq!(answers[3], Ok(json!(3)));
    }
}
