//! Running a schedule on several cores.
//!
//! A compiled schedule is split into [`Task`]s: chains of nodes that feed
//! only each other (a track's sources, fx grid and strip), ordered so that
//! every task comes after the tasks it reads from. A block runs as one
//! *job*: the audio thread opens it, then claims tasks in that order off a
//! shared counter alongside the worker threads of a [`Pool`]; a task first
//! waits (spinning) for the tasks it reads from, then runs its nodes.
//!
//! The result does not depend on how many threads take part or which one
//! runs what: each node still sums its inputs in the same fixed order into
//! its own buffer and processes it with its own state, exactly as the
//! single-threaded loop does. So playback and export stay sample-for-sample
//! identical, with or without workers.
//!
//! Inside a task, a patch's voices are split into voice groups (see
//! [`Bank`]): a thread with no task to claim, or one waiting for a task it
//! depends on, runs open voice groups instead. The groups are summed in a
//! fixed order, so this changes nothing in the output either.
//!
//! Real-time safety:
//! - nothing allocates or frees during a job (the graph is shared through
//!   an `Arc` clone, and the audio thread drops its own clone only when the
//!   job is over, while it still holds the schedule);
//! - there are no blocking locks: node and buffer cells are claimed with
//!   `try_lock`/`try_read`/`try_write`, which the task order guarantees
//!   never to collide (a collision is a bug and panics);
//! - the audio thread never waits for a worker to wake up: it works through
//!   the tasks itself and the workers join in when they can. It only spins
//!   on a task another thread has already started.
//! - waking a parked worker is one `unpark` (a futex wake on Linux, which
//!   never blocks); workers spin for a moment after each job before they
//!   park, so the several jobs of one callback reach them without it.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

use crate::instrument::Bank;
use crate::schedule::{Buf, Node, NodeKind};
use crate::transport::Transport;

/// How long a worker spins for the next job before it parks.
const SPIN: Duration = Duration::from_micros(200);

/// Jobs shorter than this run on the audio thread alone: waking workers
/// would cost more than it saves.
pub(crate) const MIN_PARALLEL_LEN: usize = 32;

/// Most worker threads an engine runs.
pub const MAX_WORKERS: usize = 15;

/// Worker threads to run beside the audio thread when nothing else is
/// chosen: half the cores the OS offers, up to 4. Gains level off past a
/// few workers (a project's heaviest track runs on one core), while every
/// worker spins for a moment after each block.
pub fn auto_workers() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    (cores / 2).min(4)
}

/// Worker threads for a choice of engine threads, the audio thread
/// included (`None`: [`auto_workers`]).
pub fn workers_for(threads: Option<usize>) -> usize {
    threads.map_or_else(auto_workers, |t| t.saturating_sub(1)).min(MAX_WORKERS)
}

/// A chain of nodes run by one thread in one go.
#[derive(Debug, Clone)]
pub(crate) struct Task {
    /// The nodes, as a range of node indices.
    pub(crate) start: u32,
    /// See `start`.
    pub(crate) end: u32,
    /// The tasks whose nodes it reads, all earlier in the order.
    pub(crate) deps: Box<[u32]>,
}

/// The part of a schedule the worker threads share: the nodes and their
/// buffers, each in its own cell.
#[derive(Debug)]
pub(crate) struct Graph {
    pub(crate) nodes: Box<[Mutex<Node>]>,
    pub(crate) bufs: Box<[RwLock<Buf>]>,
    /// The device input of the current block.
    pub(crate) input: RwLock<Buf>,
    pub(crate) tasks: Box<[Task]>,
    /// The job each task last finished in.
    done: Box<[AtomicU64]>,
    /// Tasks of the open job not finished yet.
    left: AtomicUsize,
    /// The voice banks of the patches, which threads with nothing else
    /// to do help run.
    board: Box<[Arc<Bank>]>,
    pub(crate) sample_rate: f64,
    /// Some fx sends signals back to its patch, so jobs run at most
    /// [`crate::BACK_DELAY`] samples at a time.
    pub(crate) back: bool,
    /// The project's buses, if any track uses them: the schedule silences
    /// each job's samples before it and counts them after.
    pub(crate) buses: Option<Arc<crate::Buses>>,
}

/// Gives copied nodes their own patch-to-fx signals: each patch's taps
/// are replaced by a fresh set, and the fx nodes that read them follow
/// (and the same for signals an fx sends back to its patch).
fn relink(nodes: &mut [Node]) {
    let mut moved: Vec<(Arc<crate::Taps>, Arc<crate::Taps>)> = Vec::new();
    for n in nodes.iter_mut() {
        if let NodeKind::Instrument(i) = &mut n.kind
            && let Some(old) = i.taps()
        {
            let new = old.fresh();
            i.set_taps(new.clone());
            moved.push((old, new));
        }
    }
    for n in nodes.iter_mut() {
        if let NodeKind::Fx(f) = &mut n.kind
            && let Some((_, new)) = f.taps().and_then(|t| moved.iter().find(|(old, _)| Arc::ptr_eq(old, t)))
        {
            let new = new.clone();
            f.set_taps(new);
        }
    }
    // and their layers' own outs
    let mut outs: Vec<(Arc<crate::Taps>, Arc<crate::Taps>)> = Vec::new();
    for n in nodes.iter_mut() {
        if let NodeKind::Instrument(i) = &mut n.kind
            && let Some(old) = i.outs()
        {
            let new = old.fresh();
            i.set_outs(new.clone());
            outs.push((old, new));
        }
    }
    for n in nodes.iter_mut() {
        if let NodeKind::Fx(f) = &mut n.kind
            && let Some((_, new)) = f.outs().and_then(|t| outs.iter().find(|(old, _)| Arc::ptr_eq(old, t)))
        {
            let new = new.clone();
            f.set_outs(new);
        }
    }
    // and their own fx-to-patch signals
    let mut back: Vec<(Arc<crate::Returns>, Arc<crate::Returns>)> = Vec::new();
    for n in nodes.iter_mut() {
        if let NodeKind::Fx(f) = &mut n.kind
            && let Some(old) = f.returns().cloned()
        {
            let new = old.fresh();
            f.set_returns(new.clone());
            back.push((old, new));
        }
    }
    for n in nodes.iter_mut() {
        if let NodeKind::Instrument(i) = &mut n.kind
            && let Some(old) = i.returns()
            && let Some((_, new)) = back.iter().find(|(o, _)| Arc::ptr_eq(o, &old))
        {
            i.set_returns(new.clone());
        }
    }
}

/// Gives copied nodes their own buses (the same for all of them).
fn relink_buses(nodes: &mut [Node], old: Option<&Arc<crate::Buses>>) -> Option<Arc<crate::Buses>> {
    let old = old?;
    let new = old.fresh();
    for n in nodes.iter_mut() {
        match &mut n.kind {
            NodeKind::Fx(f) if f.buses().is_some_and(|b| Arc::ptr_eq(b, old)) => f.set_buses(new.clone()),
            NodeKind::Instrument(i) if i.buses().is_some_and(|b| Arc::ptr_eq(&b, old)) => i.set_buses(new.clone()),
            _ => {}
        }
    }
    Some(new)
}

/// The buses the nodes use.
fn buses_of(nodes: &[Node]) -> Option<Arc<crate::Buses>> {
    nodes.iter().find_map(|n| match &n.kind {
        NodeKind::Fx(f) => f.buses().cloned(),
        NodeKind::Instrument(i) => i.buses(),
        _ => None,
    })
}

/// The voice banks among `nodes`.
fn board<'a>(nodes: impl Iterator<Item = &'a Node>) -> Box<[Arc<Bank>]> {
    nodes
        .filter_map(|n| match &n.kind {
            NodeKind::Instrument(i) => i.bank().cloned(),
            _ => None,
        })
        .collect()
}

impl Clone for Graph {
    fn clone(&self) -> Graph {
        let lock = |m: &Mutex<Node>| m.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let read = |b: &RwLock<Buf>| RwLock::new(b.read().unwrap_or_else(PoisonError::into_inner).clone());
        let mut nodes: Vec<Node> = self.nodes.iter().map(lock).collect();
        relink(&mut nodes);
        let buses = relink_buses(&mut nodes, self.buses.as_ref());
        let board = board(nodes.iter());
        let nodes = nodes.into_iter().map(primed).collect();
        Graph {
            nodes,
            bufs: self.bufs.iter().map(read).collect(),
            input: read(&self.input),
            tasks: self.tasks.clone(),
            done: self.tasks.iter().map(|_| AtomicU64::new(0)).collect(),
            left: AtomicUsize::new(0),
            board,
            sample_rate: self.sample_rate,
            back: self.back,
            buses,
        }
    }
}

/// What one run of the nodes covers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Job {
    pub(crate) off: usize,
    pub(crate) len: usize,
    pub(crate) pos: Option<i64>,
    pub(crate) recording: bool,
    /// The loop the playhead last came back round (see [`crate::latency`]).
    pub(crate) wrap: Option<(i64, i64)>,
    /// Where the song is, for plugins.
    pub(crate) song: Transport,
}

impl Graph {
    pub(crate) fn new(nodes: Vec<Node>, tasks: Vec<Task>, max_block: usize, sample_rate: f64) -> Graph {
        let bufs = nodes.iter().map(|_| RwLock::new(Buf::new(max_block))).collect();
        let buses = buses_of(&nodes);
        let back = buses.is_some() || nodes.iter().any(|n| matches!(&n.kind, NodeKind::Fx(f) if f.returns().is_some()));
        Graph {
            back,
            buses,
            done: tasks.iter().map(|_| AtomicU64::new(0)).collect(),
            left: AtomicUsize::new(0),
            board: board(nodes.iter()),
            nodes: nodes.into_iter().map(primed).collect(),
            bufs,
            input: RwLock::new(Buf::new(max_block)),
            tasks: tasks.into(),
            sample_rate,
        }
    }

    /// Runs every node in order on this thread, with exclusive access.
    pub(crate) fn run_serial(&mut self, job: Job) {
        let input = self.input.get_mut().unwrap_or_else(PoisonError::into_inner);
        for i in 0..self.nodes.len() {
            let (before, rest) = self.bufs.split_at_mut(i);
            let out = rest[0].get_mut().unwrap_or_else(PoisonError::into_inner);
            let node = self.nodes[i].get_mut().unwrap_or_else(PoisonError::into_inner);
            clear(out, job);
            for inp in &mut node.inputs {
                let src = before[inp.src].get_mut().unwrap_or_else(PoisonError::into_inner);
                inp.mix(out, src, job.off, job.len);
            }
            node.process(out, input, job, self.sample_rate);
        }
    }

    /// Runs the nodes of task `t`, through the cells.
    fn run_task(&self, t: usize, job: Job) {
        let task = &self.tasks[t];
        let input = self.input.try_read().expect("the input is only written between jobs");
        for i in task.start as usize..task.end as usize {
            let mut node = self.nodes[i].try_lock().expect("a node runs on one thread");
            let mut out = self.bufs[i].try_write().expect("a buffer is written by its node only");
            clear(&mut out, job);
            for inp in &mut node.inputs {
                let src = self.bufs[inp.src].try_read().expect("inputs are finished before they are read");
                inp.mix(&mut out, &src, job.off, job.len);
            }
            node.process(&mut out, &input, job, self.sample_rate);
        }
    }

    /// Claims and runs tasks until none are left, then helps run the
    /// voices of the patches still playing until every task is done.
    fn work(&self, next: &AtomicUsize, job: Job, gen_: u64) {
        loop {
            let t = next.fetch_add(1, Ordering::AcqRel);
            let Some(task) = self.tasks.get(t) else { break };
            for &d in &task.deps {
                // the task was claimed earlier by a thread that is running
                // it now, so this wait ends
                while self.done[d as usize].load(Ordering::Acquire) != gen_ {
                    self.help();
                }
            }
            self.run_task(t, job);
            self.done[t].store(gen_, Ordering::Release);
            self.left.fetch_sub(1, Ordering::Release);
        }
        while self.left.load(Ordering::Acquire) != 0 {
            self.help();
        }
    }

    /// Whether worker threads have anything to share: several tasks, or a
    /// patch whose voices they can help run.
    pub(crate) fn shares(&self) -> bool {
        self.tasks.len() > 1 || !self.board.is_empty()
    }

    /// Runs a voice group of any patch that has one open; spins a moment
    /// if none has.
    fn help(&self) {
        if !self.board.iter().any(|b| b.help()) {
            std::hint::spin_loop();
        }
    }
}

/// A node's cell, locked once here: on some platforms (macOS) a mutex
/// allocates its OS lock on first use, which must not happen in a job.
fn primed(n: Node) -> Mutex<Node> {
    let m = Mutex::new(n);
    drop(m.lock());
    m
}

fn clear(out: &mut Buf, job: Job) {
    out.l[job.off..job.off + job.len].fill(0.0);
    out.r[job.off..job.off + job.len].fill(0.0);
}

/// The open job, as the workers see it.
struct Published {
    graph: Arc<Graph>,
    job: Job,
    gen_: u64,
}

struct Shared {
    /// The graph and job; written by the audio thread only while no job
    /// is open and no worker is inside one.
    slot: RwLock<Option<Published>>,
    /// The open job's number, or 0.
    open: AtomicU64,
    /// The next task to claim.
    next: AtomicUsize,
    /// Workers inside a job.
    active: AtomicUsize,
    /// Each worker is parked (or about to be).
    parked: Box<[AtomicBool]>,
    quit: AtomicBool,
}

/// Worker threads that help the audio thread run a schedule's tasks.
pub(crate) struct Pool {
    shared: Arc<Shared>,
    threads: Box<[Thread]>,
    joins: Vec<JoinHandle<()>>,
    gen_: u64,
}

impl core::fmt::Debug for Pool {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Pool").field("workers", &self.threads.len()).finish()
    }
}

impl Pool {
    /// Starts `n` workers; each calls `setup` first (to raise its priority)
    /// and only stays if that returns true. Fewer start if the OS refuses
    /// threads. Waits until every worker has made up its mind.
    pub(crate) fn new(n: usize, setup: Arc<dyn Fn() -> bool + Send + Sync>) -> Pool {
        let n = n.min(MAX_WORKERS);
        let shared = Arc::new(Shared {
            slot: RwLock::new(None),
            open: AtomicU64::new(0),
            next: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            parked: (0..n).map(|_| AtomicBool::new(false)).collect(),
            quit: AtomicBool::new(false),
        });
        let mut joins = Vec::with_capacity(n);
        let mut threads = Vec::with_capacity(n);
        let (tell, told) = std::sync::mpsc::channel();
        for w in 0..n {
            let sh = shared.clone();
            let tell = tell.clone();
            let setup = setup.clone();
            let spawned = std::thread::Builder::new().name(format!("sat-dsp-{w}")).spawn(move || {
                let stays = setup();
                let _ = tell.send(stays);
                drop(tell);
                if stays {
                    worker(&sh, w);
                }
            });
            match spawned {
                Ok(j) => {
                    threads.push(j.thread().clone());
                    joins.push(j);
                }
                Err(_) => break,
            }
        }
        drop(tell);
        // they all ask for the same thing, so one refusal goes for all
        if told.iter().any(|stays| !stays) {
            threads.clear();
            shared.quit.store(true, Ordering::SeqCst);
            for j in &joins {
                j.thread().unpark();
            }
        }
        Pool { shared, threads: threads.into(), joins, gen_: 0 }
    }

    /// Worker threads running.
    pub(crate) fn workers(&self) -> usize {
        self.threads.len()
    }

    /// Runs one job of `graph` with the workers; returns once every task
    /// has finished.
    pub(crate) fn run(&mut self, graph: &Arc<Graph>, job: Job) {
        let sh = &*self.shared;
        self.gen_ += 1;
        let g = self.gen_;
        // no worker is inside a job here (the last one waited for them)
        *sh.slot.try_write().expect("no job is open") = Some(Published { graph: graph.clone(), job, gen_: g });
        sh.next.store(0, Ordering::Relaxed);
        graph.left.store(graph.tasks.len(), Ordering::Relaxed);
        sh.open.store(g, Ordering::SeqCst);
        for (w, t) in self.threads.iter().enumerate() {
            if sh.parked[w].load(Ordering::SeqCst) {
                t.unpark();
            }
        }
        graph.work(&sh.next, job, g);
        // every task is claimed; wait for the ones still running
        sh.open.store(0, Ordering::SeqCst);
        while sh.active.load(Ordering::SeqCst) != 0 {
            std::hint::spin_loop();
        }
        // drops the workers' clone of the graph; the schedule keeps its own
        *sh.slot.try_write().expect("the workers have left") = None;
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::SeqCst);
        for t in &self.threads {
            t.unpark();
        }
        for j in self.joins.drain(..) {
            let _ = j.join();
        }
    }
}

fn worker(sh: &Shared, w: usize) {
    let mut seen = 0;
    let mut idle = Instant::now();
    loop {
        if sh.quit.load(Ordering::Relaxed) {
            return;
        }
        let g = sh.open.load(Ordering::Acquire);
        if g != 0 && g != seen {
            seen = g;
            sh.active.fetch_add(1, Ordering::SeqCst);
            // the job may have closed between the two loads; then the audio
            // thread is already waiting for `active` to drop
            if sh.open.load(Ordering::SeqCst) == g
                && let Ok(slot) = sh.slot.try_read()
                && let Some(p) = &*slot
                && p.gen_ == g
            {
                p.graph.work(&sh.next, p.job, g);
            }
            sh.active.fetch_sub(1, Ordering::SeqCst);
            idle = Instant::now();
            continue;
        }
        if idle.elapsed() < SPIN {
            std::hint::spin_loop();
            continue;
        }
        sh.parked[w].store(true, Ordering::SeqCst);
        // a job opened after the flag was set unparks this thread; one
        // opened before it is seen here
        let g = sh.open.load(Ordering::SeqCst);
        if (g == 0 || g == seen) && !sh.quit.load(Ordering::SeqCst) {
            std::thread::park();
        }
        sh.parked[w].store(false, Ordering::SeqCst);
        idle = Instant::now();
    }
}

/// Splits nodes in dependency order into tasks and orders the tasks so
/// that each follows the tasks it reads: chains are fused, then tasks are
/// sorted by depth (stable, so ties keep the given order). Returns the new
/// node order (as old indices) and the tasks over it.
pub(crate) fn plan(inputs: &[Vec<usize>]) -> (Vec<usize>, Vec<Task>) {
    let n = inputs.len();
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, ins) in inputs.iter().enumerate() {
        for &s in ins {
            users[s].push(i);
        }
    }
    // node i continues the chain of its only input s when s feeds only i
    let follows = |i: usize| -> Option<usize> {
        match inputs[i][..] {
            [s] if users[s].len() == 1 => Some(s),
            _ => None,
        }
    };
    let mut task_of = vec![usize::MAX; n];
    let mut chains: Vec<Vec<usize>> = Vec::new();
    for i in 0..n {
        let c = match follows(i) {
            Some(s) => task_of[s],
            None => {
                chains.push(Vec::new());
                chains.len() - 1
            }
        };
        chains[c].push(i);
        task_of[i] = c;
    }
    let mut depth = vec![0usize; chains.len()];
    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); chains.len()];
    // chains are numbered by their first node, so their sources come first
    for c in 0..chains.len() {
        for &i in &chains[c] {
            for &s in &inputs[i] {
                let d = task_of[s];
                if d != c && !deps[c].contains(&d) {
                    deps[c].push(d);
                    depth[c] = depth[c].max(depth[d] + 1);
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..chains.len()).collect();
    order.sort_by_key(|&c| depth[c]);
    let mut pos_of = vec![0u32; chains.len()];
    for (p, &c) in order.iter().enumerate() {
        pos_of[c] = p as u32;
    }
    let mut nodes = Vec::with_capacity(n);
    let mut tasks = Vec::with_capacity(chains.len());
    for &c in &order {
        let start = nodes.len() as u32;
        nodes.extend_from_slice(&chains[c]);
        let mut d: Vec<u32> = deps[c].iter().map(|&x| pos_of[x]).collect();
        d.sort_unstable();
        tasks.push(Task { start, end: nodes.len() as u32, deps: d.into() });
    }
    (nodes, tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workers_that_get_no_priority_do_not_take_part() {
        assert_eq!(Pool::new(3, Arc::new(|| true)).workers(), 3);
        let first = AtomicBool::new(true);
        // one refusal is enough, and the threads end
        let p = Pool::new(3, Arc::new(move || !first.swap(false, Ordering::SeqCst)));
        assert_eq!(p.workers(), 0);
        for j in p.joins.iter() {
            let t = Instant::now();
            while !j.is_finished() && t.elapsed() < Duration::from_secs(5) {
                std::thread::yield_now();
            }
            assert!(j.is_finished());
        }
    }

    #[test]
    fn chains_fuse_and_tasks_follow_their_sources() {
        // two tracks (source -> fx -> strip), a send return fed by both
        // strips' outputs, and a master summing strips and return
        //   0 src a, 1 fx a, 2 strip a, 3 src b, 4 strip b, 5 return, 6 master
        let inputs = vec![vec![], vec![0], vec![1], vec![], vec![3], vec![2, 4], vec![2, 4, 5]];
        let (nodes, tasks) = plan(&inputs);
        assert_eq!(tasks.len(), 4, "{tasks:?}");
        let ranges: Vec<Vec<usize>> = tasks.iter().map(|t| nodes[t.start as usize..t.end as usize].to_vec()).collect();
        assert_eq!(ranges, vec![vec![0, 1, 2], vec![3, 4], vec![5], vec![6]]);
        assert_eq!(&*tasks[2].deps, &[0, 1]);
        assert_eq!(&*tasks[3].deps, &[0, 1, 2]);
        // every node comes after its inputs
        let mut at = vec![0; nodes.len()];
        for (p, &i) in nodes.iter().enumerate() {
            at[i] = p;
        }
        for (i, ins) in inputs.iter().enumerate() {
            assert!(ins.iter().all(|&s| at[s] < at[i]));
        }
    }
}
