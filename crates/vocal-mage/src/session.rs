use crate::task::{Input, InputKind, Step, Task};
use crate::{Error, ErrorCode, Event, Result};
use std::collections::VecDeque;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Input waiting for the worker: 10 s of audio at 48 kHz, or 64 KiB of text. A push into an empty queue may exceed it.
const AUDIO_SAMPLES: usize = 10 * 48_000;
const TEXT_BYTES: usize = 64 * 1024;
/// Events waiting for the reader before the worker waits too.
const OUTPUT_EVENTS: usize = 64;
/// How soon to step again a task that idles although no more input can come.
const IDLE_RETRY: Duration = Duration::from_millis(10);

#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Event(Event),
    TimedOut,
    /// The final event has been read.
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Open,
    Finishing,
    Cancelling,
    Done,
    Cancelled,
    Failed,
}

impl State {
    fn is_final(self) -> bool {
        matches!(self, State::Done | State::Cancelled | State::Failed)
    }
}

#[derive(Debug)]
enum Trigger {
    Push,
    Finish,
    Cancel,
    WorkerDone,
    WorkerError(Error),
}

/// ROADMAP section 4, cell for cell; `None` is a rejected or impossible one. New behaviour is a state or a row here,
/// never a branch in front of it.
fn transition(state: State, trigger: &Trigger) -> Option<State> {
    use State::*;
    use Trigger::*;
    match (state, trigger) {
        (Open, Push) => Some(Open),
        (Open, Finish) => Some(Finishing),
        (Open | Finishing, Cancel) => Some(Cancelling),
        (Open | Finishing, WorkerError(_)) => Some(Failed),
        (Finishing, WorkerDone) => Some(Done),
        (Cancelling, WorkerDone | WorkerError(_)) => Some(Cancelled),
        (Finishing | Cancelling | Done | Cancelled | Failed, Finish) => Some(state),
        (Cancelling | Done | Cancelled | Failed, Cancel) => Some(state),
        (Finishing | Cancelling | Done | Cancelled | Failed, Push)
        | (Open, WorkerDone)
        | (Done | Cancelled | Failed, WorkerDone | WorkerError(_)) => None,
    }
}

/// What the worker hands the task, in the order the caller asked.
enum Job {
    Input(Input),
    Finish,
}

/// An input's kind, how much of the queue it takes and how much the queue holds.
fn measure(input: &Input) -> (InputKind, usize, usize) {
    match input {
        Input::Audio(pcm) => (InputKind::Audio, pcm.len(), AUDIO_SAMPLES),
        Input::Text(text) => (InputKind::Text, text.len(), TEXT_BYTES),
    }
}

#[derive(Default)]
struct Inner {
    state: State,
    jobs: VecDeque<Job>,
    /// Samples or bytes of the inputs in `jobs`.
    queued: usize,
    events: VecDeque<Event>,
}

impl Inner {
    /// The only place the state changes. Entering a state does its work here.
    fn apply(&mut self, trigger: Trigger) -> Result<()> {
        let next = transition(self.state, &trigger)
            .ok_or_else(|| Error::new(ErrorCode::InvalidState, "the session no longer accepts this call"))?;
        if next == self.state {
            return Ok(());
        }
        self.state = next;
        match (next, trigger) {
            (State::Finishing, _) => self.jobs.push_back(Job::Finish),
            (State::Cancelling, _) => {
                self.jobs.clear();
                self.queued = 0;
                self.events.clear();
            }
            (State::Done, _) => self.events.push_back(Event::Done),
            (State::Cancelled, _) => self.events.push_back(Event::Cancelled),
            (State::Failed, Trigger::WorkerError(error)) => self.events.push_back(Event::Error(error)),
            (State::Open | State::Failed, _) => {}
        }
        Ok(())
    }
}

/// Nothing that can panic runs while `inner` is locked, so it is never poisoned.
#[derive(Default)]
struct Shared {
    inner: Mutex<Inner>,
    /// The worker waits here for input, for room to put an event and for cancel.
    worker: Condvar,
    /// Readers wait here for events.
    reader: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }
}

/// Step the task, and give it the next job whenever it has nothing left to do.
fn drive(shared: &Shared, mut task: Box<dyn Task>) -> Result<()> {
    // A new task has nothing to do until it is given a job.
    let mut step = Step::Idle;
    // The state cannot tell this: it is `Finishing` as soon as the caller asks, with `Job::Finish` maybe still queued.
    let mut told_to_finish = false;
    loop {
        match step {
            Step::Idle => {
                // After `finish` no input can come, so an idle task is waiting on something of its own.
                let patience = if told_to_finish { IDLE_RETRY } else { Duration::MAX };
                let (mut inner, _) = shared
                    .worker
                    .wait_timeout_while(shared.lock(), patience, |i| i.jobs.is_empty() && i.state != State::Cancelling)
                    .unwrap();
                let job = inner.jobs.pop_front();
                if let Some(Job::Input(input)) = &job {
                    inner.queued -= measure(input).1;
                }
                drop(inner);
                match job {
                    Some(Job::Input(input)) => task.push(input)?,
                    Some(Job::Finish) => {
                        told_to_finish = true;
                        task.finish()?;
                    }
                    None => {}
                }
            }
            Step::Working => {}
            Step::Event(event) if event.is_final() => {
                return Err(Error::new(ErrorCode::Internal, "the engine sent a final event itself"));
            }
            Step::Event(event) => {
                let mut inner = shared
                    .worker
                    .wait_while(shared.lock(), |i| i.events.len() >= OUTPUT_EVENTS && i.state != State::Cancelling)
                    .unwrap();
                if inner.state != State::Cancelling {
                    inner.events.push_back(event);
                    shared.reader.notify_all();
                }
            }
            Step::Done if told_to_finish => return Ok(()),
            Step::Done => return Err(Error::new(ErrorCode::Internal, "the engine ended before finish")),
        }
        if shared.lock().state == State::Cancelling {
            return Ok(());
        }
        step = task.step()?;
    }
}

fn work(shared: &Shared, task: Box<dyn Task>) {
    // `drive` owns the task, so it is released, panic or not, before the final event is sent.
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| drive(shared, task))).unwrap_or_else(|payload| {
        let cause = payload.downcast_ref::<&str>().copied().or(payload.downcast_ref::<String>().map(String::as_str));
        let message = format!("the engine panicked: {}", cause.unwrap_or("unknown cause"));
        Err(Error::new(ErrorCode::Internal, message))
    });
    let trigger = match outcome {
        Ok(()) => Trigger::WorkerDone,
        Err(error) => Trigger::WorkerError(error),
    };
    // Never rejected: only this thread reaches a final state, and `drive` succeeds only after `finish` or a cancel.
    let _ = shared.lock().apply(trigger);
    shared.reader.notify_all();
}

/// One stretch of listening, one spoken reply, one download or one text to clean. States: ROADMAP section 4.
///
/// Dropping it cancels, waits for the worker and releases the task.
pub struct Session {
    input: InputKind,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Session {
    /// Run `task` on its own thread.
    pub fn spawn(task: Box<dyn Task>) -> Self {
        let input = task.input_kind();
        let shared = Arc::new(Shared::default());
        if input == InputKind::None {
            // Never rejected: a new session is open.
            let _ = shared.lock().apply(Trigger::Finish);
        }
        let worker = thread::spawn({
            let shared = shared.clone();
            move || work(&shared, task)
        });
        Self { input, shared, worker: Some(worker) }
    }

    /// Copies `pcm` and returns at once.
    pub fn push_f32(&self, pcm: &[f32]) -> Result<()> {
        crate::task::check_audio(pcm)?;
        self.push(Input::Audio(pcm.to_vec()))
    }

    pub fn push_i16(&self, pcm: &[i16]) -> Result<()> {
        self.push(Input::Audio(pcm.iter().map(|&sample| f32::from(sample) / 32768.0).collect()))
    }

    pub fn push_text(&self, text: &str) -> Result<()> {
        self.push(Input::Text(text.to_owned()))
    }

    fn push(&self, input: Input) -> Result<()> {
        let (kind, size, limit) = measure(&input);
        if kind != self.input {
            return Err(Error::new(ErrorCode::InvalidArgument, "the session does not take this kind of input"));
        }
        let mut inner = self.shared.lock();
        inner.apply(Trigger::Push)?;
        // Empty entries would grow the queue without ever filling it.
        if size == 0 {
            return Ok(());
        }
        if inner.queued > 0 && inner.queued + size > limit {
            return Err(Error::new(ErrorCode::WouldBlock, "the input queue is full"));
        }
        inner.queued += size;
        inner.jobs.push_back(Job::Input(input));
        self.shared.worker.notify_one();
        Ok(())
    }

    pub fn finish(&self) -> Result<()> {
        self.signal(Trigger::Finish)
    }

    pub fn cancel(&self) -> Result<()> {
        self.signal(Trigger::Cancel)
    }

    fn signal(&self, trigger: Trigger) -> Result<()> {
        let result = self.shared.lock().apply(trigger);
        self.shared.worker.notify_one();
        result
    }

    /// Wait up to `timeout` (`None`: for ever) for the next event.
    pub fn next(&self, timeout: Option<Duration>) -> Result<Next> {
        let (mut inner, _) = self
            .shared
            .reader
            .wait_timeout_while(self.shared.lock(), timeout.unwrap_or(Duration::MAX), |i| {
                i.events.is_empty() && !i.state.is_final()
            })
            .unwrap();
        Ok(match inner.events.pop_front() {
            Some(event) => {
                self.shared.worker.notify_one();
                Next::Event(event)
            }
            None if inner.state.is_final() => Next::End,
            None => Next::TimedOut,
        })
    }

    /// Every remaining event, the final one included. Blocks between them.
    pub fn events(&self) -> impl Iterator<Item = Event> + '_ {
        std::iter::from_fn(|| match self.next(None) {
            Ok(Next::Event(event)) => Some(event),
            _ => None,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Cancel is never rejected, and the worker catches every panic.
        let _ = self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::time::Instant;

    const PATIENCE: Duration = Duration::from_secs(5);

    /// One call the worker made on its task.
    #[derive(Debug, PartialEq)]
    enum Call {
        Push(Input),
        Finish,
        Step,
    }

    /// A task made of one function. Its answer to `push` and `finish` only matters when it is an error.
    struct Fake<F>(InputKind, F);

    impl<F: FnMut(Call) -> Result<Step> + Send> Task for Fake<F> {
        fn input_kind(&self) -> InputKind {
            self.0
        }
        fn push(&mut self, input: Input) -> Result<()> {
            (self.1)(Call::Push(input)).map(drop)
        }
        fn finish(&mut self) -> Result<()> {
            (self.1)(Call::Finish).map(drop)
        }
        fn step(&mut self) -> Result<Step> {
            (self.1)(Call::Step)
        }
    }

    fn fake(kind: InputKind, task: impl FnMut(Call) -> Result<Step> + Send + 'static) -> Session {
        Session::spawn(Box::new(Fake(kind, task)))
    }

    /// Gives back every input as an event, then ends.
    fn echo(kind: InputKind) -> Session {
        let (mut pending, mut finished) = (None, false);
        fake(kind, move |call| {
            Ok(match call {
                Call::Push(Input::Audio(samples)) => {
                    pending = Some(Event::Audio { samples, sample_rate: 24_000 });
                    Step::Working
                }
                Call::Push(Input::Text(text)) => {
                    pending = Some(Event::Text { text });
                    Step::Working
                }
                Call::Finish => {
                    finished = true;
                    Step::Working
                }
                Call::Step => match pending.take() {
                    Some(event) => Step::Event(event),
                    None if finished => Step::Done,
                    None => Step::Idle,
                },
            })
        })
    }

    /// A session driven by hand: the task reports every call, and each `step` waits for the next order. Once `orders`
    /// is dropped every step answers `Done`.
    struct Scripted {
        session: Session,
        orders: Sender<Result<Step>>,
        calls: Receiver<Call>,
        /// Also held by the task, to see when it is released.
        alive: Arc<()>,
    }

    fn scripted(kind: InputKind) -> Scripted {
        let (orders, inbox) = channel::<Result<Step>>();
        let (report, calls) = channel();
        let alive = Arc::new(());
        let held = alive.clone();
        let session = fake(kind, move |call| {
            let _held = &held;
            let step = call == Call::Step;
            let _ = report.send(call);
            if step { inbox.recv().unwrap_or(Ok(Step::Done)) } else { Ok(Step::Working) }
        });
        Scripted { session, orders, calls, alive }
    }

    impl Scripted {
        /// The calls up to and including the next `step`, inside which the worker now waits.
        fn until_step(&self) -> Vec<Call> {
            let mut calls = Vec::new();
            while calls.last() != Some(&Call::Step) {
                calls.push(self.calls.recv_timeout(PATIENCE).expect("the worker never stepped"));
            }
            calls
        }
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < PATIENCE, "never happened: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn state(session: &Session) -> State {
        session.shared.lock().state
    }

    /// Every event up to `End`.
    fn drain(session: &Session) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            match session.next(Some(PATIENCE)).unwrap() {
                Next::Event(event) => events.push(event),
                Next::End => return events,
                Next::TimedOut => panic!("the session never ended; got {events:?}"),
            }
        }
    }

    fn broken() -> Error {
        Error::new(ErrorCode::Model, "broken")
    }

    fn progress(done: u64) -> Event {
        Event::Progress { done, total: 0 }
    }

    /// A text session in `want`. In the states that are not final the worker is inside `step`.
    fn reach(want: State) -> Scripted {
        let s = scripted(InputKind::Text);
        s.session.push_text("x").unwrap();
        s.until_step();
        match want {
            State::Open => {}
            State::Finishing | State::Done => {
                s.session.finish().unwrap();
                s.orders.send(Ok(Step::Idle)).unwrap();
                s.until_step();
                if want == State::Done {
                    s.orders.send(Ok(Step::Done)).unwrap();
                }
            }
            State::Cancelling => s.session.cancel().unwrap(),
            State::Cancelled => {
                s.session.cancel().unwrap();
                s.orders.send(Ok(Step::Working)).unwrap();
            }
            State::Failed => s.orders.send(Err(broken())).unwrap(),
        }
        until("the starting state", || state(&s.session) == want);
        s
    }

    #[test]
    fn every_state_and_event() {
        use State::*;
        use Trigger::*;
        // (name, state, event, ROADMAP's cell; None: rejected or not possible)
        let rows = [
            ("open push", Open, Push, Some(Open)),
            ("open finish", Open, Finish, Some(Finishing)),
            ("open cancel", Open, Cancel, Some(Cancelling)),
            ("open worker done", Open, WorkerDone, None),
            ("open worker error", Open, WorkerError(broken()), Some(Failed)),
            ("finishing push", Finishing, Push, None),
            ("finishing finish", Finishing, Finish, Some(Finishing)),
            ("finishing cancel", Finishing, Cancel, Some(Cancelling)),
            ("finishing worker done", Finishing, WorkerDone, Some(Done)),
            ("finishing worker error", Finishing, WorkerError(broken()), Some(Failed)),
            ("cancelling push", Cancelling, Push, None),
            ("cancelling finish", Cancelling, Finish, Some(Cancelling)),
            ("cancelling cancel", Cancelling, Cancel, Some(Cancelling)),
            ("cancelling worker done", Cancelling, WorkerDone, Some(Cancelled)),
            ("cancelling worker error", Cancelling, WorkerError(broken()), Some(Cancelled)),
            ("done push", Done, Push, None),
            ("done finish", Done, Finish, Some(Done)),
            ("done cancel", Done, Cancel, Some(Done)),
            ("done worker done", Done, WorkerDone, None),
            ("done worker error", Done, WorkerError(broken()), None),
            ("cancelled push", Cancelled, Push, None),
            ("cancelled finish", Cancelled, Finish, Some(Cancelled)),
            ("cancelled cancel", Cancelled, Cancel, Some(Cancelled)),
            ("cancelled worker done", Cancelled, WorkerDone, None),
            ("cancelled worker error", Cancelled, WorkerError(broken()), None),
            ("failed push", Failed, Push, None),
            ("failed finish", Failed, Finish, Some(Failed)),
            ("failed cancel", Failed, Cancel, Some(Failed)),
            ("failed worker done", Failed, WorkerDone, None),
            ("failed worker error", Failed, WorkerError(broken()), None),
        ];
        for (name, from, trigger, next) in rows {
            assert_eq!(transition(from, &trigger), next, "{name}");

            // The same cell in a running session. A final one has no worker left to report anything.
            let from_worker = matches!(trigger, WorkerDone | WorkerError(_));
            if from.is_final() && from_worker {
                continue;
            }
            let s = reach(from);
            let result = match trigger {
                Push => s.session.push_text("y"),
                Finish => s.session.finish(),
                Cancel => s.session.cancel(),
                WorkerDone => s.orders.send(Ok(Step::Done)).map_err(|_| broken()),
                WorkerError(error) => s.orders.send(Err(error)).map_err(|_| broken()),
            };
            let rejected = (next.is_none() && !from_worker).then_some(ErrorCode::InvalidState);
            assert_eq!(result.err().map(|e| e.code), rejected, "{name}");
            // A task that reports done while open is broken, and fails the session.
            let after = next.unwrap_or(if from_worker { Failed } else { from });
            until(name, || state(&s.session) == after);

            s.session.cancel().unwrap();
            drop(s.orders);
            let events = drain(&s.session);
            // One final event; a session still live was cancelled just now.
            assert!(
                matches!(
                    (after, &events[..]),
                    (Done, [Event::Done])
                        | (Failed, [Event::Error(_)])
                        | (Open | Finishing | Cancelling | Cancelled, [Event::Cancelled])
                ),
                "{name}: {events:?}"
            );
            assert_eq!(s.session.next(None), Ok(Next::End), "{name}");
        }
    }

    #[test]
    fn audio_and_text_come_through_in_order() {
        let session = echo(InputKind::Audio);
        session.push_f32(&[0.5]).unwrap();
        session.push_i16(&[i16::MIN, 0, 16384, i16::MAX]).unwrap();
        session.push_f32(&[]).unwrap();
        session.finish().unwrap();
        let audio = |samples: &[f32]| Event::Audio { samples: samples.to_vec(), sample_rate: 24_000 };
        assert_eq!(drain(&session), [audio(&[0.5]), audio(&[-1.0, 0.0, 0.5, 32767.0 / 32768.0]), Event::Done]);

        let session = echo(InputKind::Text);
        session.push_text("one ").unwrap();
        session.push_text("two").unwrap();
        session.finish().unwrap();
        let text = |text: &str| Event::Text { text: text.into() };
        assert_eq!(session.events().collect::<Vec<_>>(), [text("one "), text("two"), Event::Done]);
    }

    #[test]
    fn wrong_input_kind_is_an_invalid_argument() {
        type Push = fn(&Session) -> Result<()>;
        let rows: [(&str, InputKind, Push); 6] = [
            ("text into audio", InputKind::Audio, |s| s.push_text("a")),
            ("f32 into text", InputKind::Text, |s| s.push_f32(&[0.0])),
            ("i16 into text", InputKind::Text, |s| s.push_i16(&[0])),
            ("f32 into none", InputKind::None, |s| s.push_f32(&[0.0])),
            ("i16 into none", InputKind::None, |s| s.push_i16(&[0])),
            ("text into none", InputKind::None, |s| s.push_text("a")),
        ];
        for (name, kind, push) in rows {
            let s = scripted(kind);
            assert_eq!(push(&s.session).map_err(|e| e.code), Err(ErrorCode::InvalidArgument), "{name}");
            drop(s.orders);
        }
    }

    #[test]
    fn no_input_starts_finishing() {
        let s = scripted(InputKind::None);
        assert_eq!(state(&s.session), State::Finishing);
        assert_eq!(s.until_step(), [Call::Finish, Call::Step]);
        s.orders.send(Ok(Step::Event(progress(1)))).unwrap();
        s.orders.send(Ok(Step::Done)).unwrap();
        assert_eq!(drain(&s.session), [progress(1), Event::Done]);
    }

    #[test]
    fn a_full_input_queue_takes_nothing() {
        const A: usize = AUDIO_SAMPLES;
        const T: usize = TEXT_BYTES;
        // (name, kind, pushes in order as (size, accepted))
        type Row = (&'static str, InputKind, &'static [(usize, bool)]);
        let rows: [Row; 6] = [
            ("audio: huge into empty", InputKind::Audio, &[(3 * A, true), (1, false), (0, true)]),
            ("audio: exactly full", InputKind::Audio, &[(A - 1, true), (1, true), (1, false)]),
            ("audio: no partial take", InputKind::Audio, &[(1, true), (A, false), (A - 1, true), (1, false)]),
            ("text: huge into empty", InputKind::Text, &[(3 * T, true), (1, false), (0, true)]),
            ("text: exactly full", InputKind::Text, &[(T - 1, true), (1, true), (1, false)]),
            ("text: no partial take", InputKind::Text, &[(1, true), (T, false), (T - 1, true), (1, false)]),
        ];
        for (name, kind, pushes) in rows {
            let s = scripted(kind);
            let push = |size: usize| {
                let result = match kind {
                    InputKind::Audio => s.session.push_f32(&vec![0.0; size]),
                    _ => s.session.push_text(&"a".repeat(size)),
                };
                result.map_err(|e| e.code)
            };
            // The worker takes this one and stays in `step`, leaving the queue empty.
            push(1).unwrap();
            s.until_step();
            for &(size, accepted) in pushes {
                let want = if accepted { Ok(()) } else { Err(ErrorCode::WouldBlock) };
                assert_eq!(push(size), want, "{name}: push of {size}");
            }
            for &(size, _) in pushes.iter().filter(|&&(size, accepted)| accepted && size > 0) {
                s.orders.send(Ok(Step::Idle)).unwrap();
                let calls = s.until_step();
                assert!(matches!(&calls[..], [Call::Push(input), _] if measure(input).1 == size), "{name}");
            }
            assert_eq!(push(1), Ok(()), "{name}: room again");
            s.session.cancel().unwrap();
            drop(s.orders);
        }
    }

    #[test]
    fn a_slow_reader_holds_the_worker_and_loses_nothing() {
        let made = Arc::new(AtomicUsize::new(0));
        let count = made.clone();
        let session = fake(InputKind::None, move |call| {
            Ok(match call {
                Call::Step => match count.fetch_add(1, Ordering::SeqCst) {
                    n @ 0..1000 => Step::Event(progress(n as u64)),
                    _ => Step::Done,
                },
                _ => Step::Working,
            })
        });
        until("a full queue", || session.shared.lock().events.len() == OUTPUT_EVENTS);
        thread::sleep(Duration::from_millis(30));
        // The queue, and the one event in the worker's hand.
        assert_eq!(made.load(Ordering::SeqCst), OUTPUT_EVENTS + 1);
        let want: Vec<_> = (0..1000).map(progress).chain([Event::Done]).collect();
        assert_eq!(drain(&session), want);
    }

    /// A session whose worker is blocked on a full output queue.
    fn blocked() -> Scripted {
        let s = scripted(InputKind::None);
        for n in 0..=OUTPUT_EVENTS {
            s.orders.send(Ok(Step::Event(progress(n as u64)))).unwrap();
        }
        until("a full queue", || s.session.shared.lock().events.len() == OUTPUT_EVENTS);
        s
    }

    #[test]
    fn cancel_frees_a_blocked_worker_and_discards_unread_events() {
        let s = blocked();
        s.session.cancel().unwrap();
        assert_eq!(drain(&s.session), [Event::Cancelled]);
        assert_eq!(Arc::strong_count(&s.alive), 1, "the task is released before the final event");
    }

    #[test]
    fn cancel_discards_queued_input() {
        let s = reach(State::Open);
        s.session.push_text("never seen").unwrap();
        s.session.cancel().unwrap();
        drop(s.orders);
        assert_eq!(drain(&s.session), [Event::Cancelled]);
        assert_eq!(s.calls.try_iter().count(), 0);
    }

    #[test]
    fn drop_releases_the_task_from_any_state() {
        type Start = fn() -> Scripted;
        let rows: [(&str, Start); 8] = [
            ("waiting for input", || scripted(InputKind::Text)),
            ("open, in a step", || reach(State::Open)),
            ("finishing", || reach(State::Finishing)),
            ("cancelling", || reach(State::Cancelling)),
            ("done", || reach(State::Done)),
            ("cancelled", || reach(State::Cancelled)),
            ("failed", || reach(State::Failed)),
            ("blocked on a full queue", blocked),
        ];
        for (name, start) in rows {
            let Scripted { session, orders, calls: _, alive } = start();
            // A step in progress ends a little after the drop has begun.
            let release = thread::spawn(move || {
                thread::sleep(Duration::from_millis(10));
                drop(orders);
            });
            drop(session);
            assert_eq!(Arc::strong_count(&alive), 1, "{name}");
            release.join().unwrap();
        }
    }

    #[test]
    fn done_before_the_task_was_told_to_finish_is_an_error() {
        type Queue = fn(&Session);
        // (name, what the app queued while the task was in the step that answers `Done`)
        let rows: [(&str, Queue); 3] = [
            ("nothing queued", |_| {}),
            ("finish queued", |s| s.finish().unwrap()),
            ("input and finish queued", |s| {
                s.push_text("unread").unwrap();
                s.finish().unwrap();
            }),
        ];
        for (name, queue) in rows {
            let s = reach(State::Open);
            queue(&s.session);
            s.orders.send(Ok(Step::Done)).unwrap();
            let events = drain(&s.session);
            assert!(
                matches!(&events[..], [Event::Error(e)] if e.code == ErrorCode::Internal && e.message.contains("before finish")),
                "{name}: {events:?}"
            );
        }
    }

    #[test]
    fn a_failing_task_ends_in_one_error() {
        type At = fn(&Call) -> bool;
        type Fail = fn() -> Result<Step>;
        let push: At = |call| matches!(call, Call::Push(_));
        let finish: At = |call| *call == Call::Finish;
        let step: At = |call| *call == Call::Step;
        let rows: [(&str, At, Fail, ErrorCode, &str); 7] = [
            ("push errors", push, || Err(broken()), ErrorCode::Model, "broken"),
            ("finish errors", finish, || Err(broken()), ErrorCode::Model, "broken"),
            ("step errors", step, || Err(broken()), ErrorCode::Model, "broken"),
            ("push panics", push, || panic!("boom"), ErrorCode::Internal, "boom"),
            ("finish panics", finish, || panic!("boom {}", 2), ErrorCode::Internal, "boom 2"),
            ("step panics", step, || panic!("boom"), ErrorCode::Internal, "boom"),
            ("step sends a final event", step, || Ok(Step::Event(Event::Done)), ErrorCode::Internal, "final event"),
        ];
        for (name, at, fail, code, message) in rows {
            let session = fake(InputKind::Text, move |call| {
                if at(&call) {
                    fail()
                } else if call == Call::Step {
                    Ok(Step::Idle)
                } else {
                    Ok(Step::Working)
                }
            });
            session.push_text("a").unwrap();
            session.finish().unwrap();
            let events = drain(&session);
            assert!(
                matches!(&events[..], [Event::Error(e)] if e.code == code && e.message.contains(message)),
                "{name}: {events:?}"
            );
            assert_eq!(session.push_text("b").map_err(|e| e.code), Err(ErrorCode::InvalidState), "{name}");
        }
    }

    #[test]
    fn next_waits_as_long_as_asked() {
        let session = echo(InputKind::Text);
        assert_eq!(session.next(Some(Duration::ZERO)), Ok(Next::TimedOut));
        let start = Instant::now();
        assert_eq!(session.next(Some(Duration::from_millis(30))), Ok(Next::TimedOut));
        assert!(start.elapsed() >= Duration::from_millis(30));
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(20));
                session.push_text("late").unwrap();
            });
            assert_eq!(session.next(None), Ok(Next::Event(Event::Text { text: "late".into() })));
        });
    }

    #[test]
    fn an_idle_task_is_not_spun() {
        // (name, finish, most steps expected in 100 ms after one push)
        for (name, finish, most) in [("open", false, 1), ("finishing", true, 15)] {
            let steps = Arc::new(AtomicUsize::new(0));
            let count = steps.clone();
            let session = fake(InputKind::Text, move |call| {
                if call == Call::Step {
                    count.fetch_add(1, Ordering::SeqCst);
                }
                Ok(Step::Idle)
            });
            session.push_text("a").unwrap();
            if finish {
                session.finish().unwrap();
            }
            thread::sleep(Duration::from_millis(100));
            let taken = steps.load(Ordering::SeqCst);
            // Finishing adds the step after `finish`, and then retries slowly.
            assert!((1..=most).contains(&taken), "{name}: {taken} steps");
            session.cancel().unwrap();
            assert_eq!(drain(&session), [Event::Cancelled], "{name}");
        }
    }

    #[test]
    fn push_next_finish_and_cancel_race_safely() {
        fn shared<T: Send + Sync>() {}
        shared::<Session>();

        for round in 0..200u64 {
            let session = echo(InputKind::Text);
            let cancel = round % 2 == 0;
            let (accepted, events) = thread::scope(|scope| {
                let pusher = scope.spawn(|| {
                    let mut accepted = 0;
                    loop {
                        match session.push_text("word").map_err(|e| e.code) {
                            Ok(()) => accepted += 1,
                            Err(ErrorCode::WouldBlock) => thread::yield_now(),
                            Err(code) => {
                                assert_eq!(code, ErrorCode::InvalidState);
                                return accepted;
                            }
                        }
                    }
                });
                let reader = scope.spawn(|| drain(&session));
                thread::sleep(Duration::from_micros(round * 5));
                if cancel { session.cancel() } else { session.finish() }.unwrap();
                (pusher.join().unwrap(), reader.join().unwrap())
            });
            let (last, before) = events.split_last().expect("a final event");
            assert!(before.iter().all(|e| !e.is_final()), "round {round}");
            if cancel {
                assert_eq!(*last, Event::Cancelled, "round {round}");
            } else {
                assert_eq!((last, before.len()), (&Event::Done, accepted), "round {round}");
            }
        }
    }
}
