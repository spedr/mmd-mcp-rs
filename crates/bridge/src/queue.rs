//! Hands requests from pipe threads to MMD's UI thread.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mmd_protocol::{Request, Response};

use crate::{read, ui};

/// How long MMD may stay busy, without a dialog open, before a request gives up.
const PICKUP_TIMEOUT: Duration = Duration::from_secs(30);
const CHECK_INTERVAL: Duration = Duration::from_millis(500);
const DROPPED: &str = "the bridge dropped the request";

type Reply = Result<Response, String>;

struct Job {
    id: u64,
    request: Request,
    reply: Sender<Reply>,
}

static QUEUE: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// The run that is waiting for MMD to render frames.
    static WAITING: RefCell<Option<(ui::Runner, Sender<Reply>)>> = const { RefCell::new(None) };
}

fn queue() -> MutexGuard<'static, VecDeque<Job>> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs a request on the UI thread and waits for its result.
pub(crate) fn call(request: Request) -> Reply {
    let (reply, result) = channel();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    queue().push_back(Job { id, request, reply });
    let started = Instant::now();
    loop {
        match result.recv_timeout(CHECK_INTERVAL) {
            Ok(reply) => return reply,
            Err(RecvTimeoutError::Disconnected) => return Err(DROPPED.into()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        let reason = match ui::open_dialog() {
            Some(title) => format!("MMD is waiting for someone to close its \"{title}\" dialog"),
            None if started.elapsed() < PICKUP_TIMEOUT => continue,
            None => "MMD is busy; nothing was changed".into(),
        };
        let mut jobs = queue();
        let Some(index) = jobs.iter().position(|job| job.id == id) else { break };
        jobs.remove(index);
        return Err(reason);
    }
    // The UI thread has the job now, and loading a large file can take a while.
    result.recv().unwrap_or_else(|_| Err(DROPPED.into()))
}

/// Serves queued requests. MMD's main loop calls this between frames.
pub(crate) fn drain() {
    if let Some((runner, reply)) = WAITING.take() {
        advance(runner, reply);
        return;
    }
    let Some(job) = queue().pop_front() else {
        return;
    };
    match job.request {
        Request::Run(run) => match ui::Runner::new(run) {
            Ok(runner) => advance(runner, job.reply),
            Err(error) => {
                let _ = job.reply.send(Err(error));
            }
        },
        Request::Read(request) => {
            // The caller is gone if this fails, and nothing else needs the result.
            let _ = job.reply.send(guarded(|| read::answer(&request)));
        }
    }
}

fn advance(mut runner: ui::Runner, reply: Sender<Reply>) {
    match guarded(|| runner.advance()) {
        Ok(None) => WAITING.set(Some((runner, reply))),
        result => {
            let _ = reply.send(runner.finish(result.err()).map(Response::Ran));
        }
    }
}

/// Keeps a bridge bug from unwinding into MMD.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err("the bridge panicked".into()))
}
