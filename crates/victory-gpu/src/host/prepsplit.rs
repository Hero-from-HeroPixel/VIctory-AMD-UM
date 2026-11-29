//! What the "preparing per frame, the submitting thread" line leaves
//! unnamed, broken down (diagnostics build). That line ([`super::split_line`])
//! gives "the lists' steps" whole, with the refreshes and the copies and
//! fills among them: in the world some 7-8 of its 26 ms are neither. And it
//! gives "planning steps done on the card" (3-4.5 ms a frame for some 50
//! fills) and the wait at the end "for the heaps' records" (3-4 ms) whole.
//! Here, per frame, with the same submissions counted (every one prepared,
//! on whatever thread holds the submission lock):
//!
//! - the lists' steps by part of [`super::Host::submit`]: the refreshes ahead
//!   of writes, the lists' steps walked ([`super::HostList::run_deferred`]),
//!   the lists' preludes, the fills left (`VICTORY_WIDE_FILLS`), the last
//!   refreshes; each with the refreshes done inside it;
//! - with `VICTORY_STEP_KINDS=1` (off unless set: a clock read at each
//!   change of kind, some thousands a frame), the steps walked by kind:
//!   what each kind of step costs with what it calls (a title copy's fills
//!   and refreshes before it, a shader write's flush of its copy), how many
//!   there were, and what lies between the steps;
//! - the planning of steps done on the card by part ([`super::card_steps`]);
//! - the end: the wait for the heaps' records' thread against the slots that
//!   waited for a texture's host copy ([`crate::descriptor::make_waiting`]).
//!   (What that thread did while it was waited for is on the descriptor
//!   lines already: "submissions' waits for the heaps' records".)
//!
//! What `VICTORY_CRITICAL_PATH=1` says of the refresh flushes and the
//! timeline (`VICTORY_TIMELINE`) of single frames is not said again here.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use super::Step;

/// Parts of "the lists' steps", in order.
pub(super) const S_AHEAD: usize = 0;
pub(super) const S_WALK: usize = 1;
pub(super) const S_PRELUDES: usize = 2;
pub(super) const S_FILLS: usize = 3;
pub(super) const S_LAST: usize = 4;
const S_PARTS: usize = 5;
const S_NAMES: [&str; S_PARTS] = [
    "refreshes ahead of writes",
    "the lists' steps walked",
    "the lists' preludes (texture uploads)",
    "the fills left (VICTORY_WIDE_FILLS)",
    "the last refreshes (the flush)",
];
static STEPS_NS: [AtomicU64; S_PARTS] = [const { AtomicU64::new(0) }; S_PARTS];

/// The parts of one submission's "lists' steps".
pub(super) struct Marks(Instant);

impl Marks {
    pub(super) fn begin() -> Marks {
        WIDE_HERE.set(Some([0; W_FIELDS]));
        Marks(Instant::now())
    }

    /// What came since the last mark was `part`.
    pub(super) fn mark(&mut self, part: usize) {
        let now = Instant::now();
        STEPS_NS[part].fetch_add((now - self.0).as_nanos() as u64, Relaxed);
        self.0 = now;
        if let Some(here) = WIDE_HERE.get() {
            for (sum, n) in WIDE[part].iter().zip(here) {
                sum.fetch_add(n, Relaxed);
            }
            WIDE_HERE.set((part != S_LAST).then_some([0; W_FIELDS]));
        }
    }
}

/// Of a call of the work spread over threads (`crate::shadow`'s `wide`): the
/// calling thread's own share (queueing the jobs, waking helpers, the jobs it
/// took), in ns; its standing after that for the helpers' last pieces, in
/// ns; calls; jobs it took; jobs.
const W_OWN: usize = 0;
const W_STAND: usize = 1;
const W_CALLS: usize = 2;
const W_TAKEN: usize = 3;
const W_JOBS: usize = 4;
const W_FIELDS: usize = 5;
/// By part of the lists' steps; at [`S_PARTS`], calls on other threads or
/// outside a preparing (the merge of what shaders wrote, for one).
static WIDE: [[AtomicU64; W_FIELDS]; S_PARTS + 1] = [const { [const { AtomicU64::new(0) }; W_FIELDS] }; S_PARTS + 1];

thread_local! {
    /// The work spread over threads in the part of a preparing under way on
    /// this thread (`None`: no preparing is).
    static WIDE_HERE: Cell<Option<[u64; W_FIELDS]>> = const { Cell::new(None) };
}

/// A call of the work spread over threads is over: `own` was this thread's
/// share, `stand` its standing for the helpers after it, `taken` of the
/// `jobs` were its own.
pub(crate) fn wide_done(own: std::time::Duration, stand: std::time::Duration, taken: usize, jobs: usize) {
    let call = [own.as_nanos() as u64, stand.as_nanos() as u64, 1, taken as u64, jobs as u64];
    match WIDE_HERE.get() {
        Some(mut here) => {
            for (sum, n) in here.iter_mut().zip(call) {
                *sum += n;
            }
            WIDE_HERE.set(Some(here));
        }
        None => {
            for (sum, n) in WIDE[S_PARTS].iter().zip(call) {
                sum.fetch_add(n, Relaxed);
            }
        }
    }
}

/// The work spread over threads of one part per frame, for the line, from
/// its sums since the last line (taken out): "N calls (J jobs, T its own)
/// X ms its own share, Y ms standing for the helpers' last pieces".
fn wide_part(sums: &[AtomicU64; W_FIELDS], frames: f64) -> Option<String> {
    let n = sums.each_ref().map(|n| n.swap(0, Relaxed) as f64 / frames);
    let (own, stand, calls, taken, jobs) = (n[W_OWN], n[W_STAND], n[W_CALLS], n[W_TAKEN], n[W_JOBS]);
    (calls > 0.0).then(|| {
        format!(
            "{calls:.0} calls ({jobs:.0} jobs, {taken:.0} its own) {:.2} its own share, {:.2} standing for the helpers' last pieces",
            own / 1e6,
            stand / 1e6
        )
    })
}

/// Kinds of the lists' steps, and what comes after the walk.
const K_REFRESH: usize = 0;
const K_COPY: usize = 1;
const K_FILL: usize = 2;
const K_PLACED: usize = 3;
const K_RUN: usize = 4;
const K_HOST: usize = 5;
const K_GPU_WRITE: usize = 6;
const K_TEXTURE: usize = 7;
const K_TAKEN: usize = 8;
const K_CLAIMS: usize = 9;
const KINDS: usize = 10;
const KIND_NAMES: [&str; KINDS] = [
    "refreshes noted",
    "title buffer copies (with the fills and refreshes before them)",
    "fills of upload memory",
    "copies at their place",
    "steps of ours that may write anywhere",
    "steps of ours on host memory",
    "shader writes declared (their copy's refreshes flushed, snapshots)",
    "textures noted",
    "copies and fills left to the card",
    "textures claimed after the walk (refreshed, uploads chosen)",
];
static KIND_NS: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
static KIND_N: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
/// Walks timed by kind, and their nanoseconds whole.
static WALKS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Whether the steps are timed by kind (`VICTORY_STEP_KINDS=1`).
fn kinds_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::switch::on("VICTORY_STEP_KINDS"))
}

/// What kind of step `step` is; `taken`: whether it is done on the card.
fn kind_of(step: &Step, taken: impl FnOnce() -> bool) -> usize {
    if matches!(step, Step::Copy(..) | Step::Fill(..)) && taken() {
        return K_TAKEN;
    }
    match step {
        Step::Copy(..) => K_COPY,
        Step::Fill(..) => K_FILL,
        Step::Placed(_) => K_PLACED,
        Step::Refresh(..) => K_REFRESH,
        Step::Run(_) => K_RUN,
        Step::Host(..) => K_HOST,
        Step::GpuWrite(..) => K_GPU_WRITE,
        Step::Texture(_) => K_TEXTURE,
    }
}

/// The kinds of step of one walk: a step's time runs from its start to the
/// start of the next of another kind (steps of one kind in a row share one
/// clock read).
pub(super) struct Kinds {
    /// When the walk began, the kind under way and since when (`None`: off).
    on: Option<(Instant, usize, Instant)>,
}

impl Kinds {
    pub(super) fn begin() -> Kinds {
        Kinds {
            on: kinds_on().then(|| {
                let now = Instant::now();
                (now, KINDS, now)
            }),
        }
    }

    fn at(&mut self, kind: usize) {
        let Some((_, under_way, since)) = &mut self.on else {
            return;
        };
        KIND_N[kind].fetch_add(1, Relaxed);
        if *under_way == kind {
            return;
        }
        let now = Instant::now();
        if *under_way < KINDS {
            KIND_NS[*under_way].fetch_add((now - *since).as_nanos() as u64, Relaxed);
        }
        (*under_way, *since) = (kind, now);
    }

    /// A step begins.
    pub(super) fn step(&mut self, step: &Step, taken: impl FnOnce() -> bool) {
        if self.on.is_some() {
            self.at(kind_of(step, taken));
        }
    }

    /// The walk is over; the textures are claimed.
    pub(super) fn claims(&mut self) {
        self.at(K_CLAIMS);
    }

    /// The call ends.
    pub(super) fn end(self) {
        let Some((began, under_way, since)) = self.on else {
            return;
        };
        let now = Instant::now();
        if under_way < KINDS {
            KIND_NS[under_way].fetch_add((now - since).as_nanos() as u64, Relaxed);
        }
        WALKS[0].fetch_add(1, Relaxed);
        WALKS[1].fetch_add((now - began).as_nanos() as u64, Relaxed);
    }
}

/// Parts of planning the steps done on the card ([`super::Host::card_steps`]).
pub(super) const C_LINE: usize = 0;
pub(super) const C_IN_WAY: usize = 1;
pub(super) const C_COPIED: usize = 2;
pub(super) const C_DOES: usize = 3;
pub(super) const C_PLAN: usize = 4;
pub(super) const C_HOLDERS: usize = 5;
pub(super) const C_LIST: usize = 6;
const C_PARTS: usize = 7;
const C_NAMES: [&str; C_PARTS] = [
    "the flights' writes taken from the line",
    "whether they are in the way",
    "whether a copy done on the card is read elsewhere",
    "what the steps do",
    "the plan",
    "what holds their bytes",
    "the list of the steps",
];
static CARD_NS: [AtomicU64; C_PARTS] = [const { AtomicU64::new(0) }; C_PARTS];
/// Plannings, those that went past the look whether flights are in the way.
static CARD_N: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

thread_local! {
    /// The planning under way on this thread: its part and since when.
    static CARD_PART: Cell<Option<(usize, Instant)>> = const { Cell::new(None) };
}

/// One planning of the steps done on the card; its last part ends when it
/// is dropped, however the planning returns.
pub(super) struct CardPlan;

impl CardPlan {
    pub(super) fn begin() -> CardPlan {
        CARD_N[0].fetch_add(1, Relaxed);
        CARD_PART.set(Some((C_LINE, Instant::now())));
        CardPlan
    }
}

impl Drop for CardPlan {
    fn drop(&mut self) {
        if let Some((part, since)) = CARD_PART.take() {
            CARD_NS[part].fetch_add(since.elapsed().as_nanos() as u64, Relaxed);
        }
    }
}

/// The planning under way goes on with `part`.
pub(super) fn card(part: usize) {
    if let Some((was, since)) = CARD_PART.get() {
        let now = Instant::now();
        CARD_NS[was].fetch_add((now - since).as_nanos() as u64, Relaxed);
        CARD_PART.set(Some((part, now)));
        if part == C_DOES {
            CARD_N[1].fetch_add(1, Relaxed);
        }
    }
}

/// The end of the preparing: the wait for the heaps' records, and the whole
/// from that wait's start to the slots that waited made.
static END_NS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A submission waited `ns` for the heaps' records' thread.
pub(crate) fn heaps_waited(ns: u64) {
    END_NS[0].fetch_add(ns, Relaxed);
}

/// The end of a preparing that began at `since` is over.
pub(super) fn end_done(since: Instant) {
    END_NS[1].fetch_add(since.elapsed().as_nanos() as u64, Relaxed);
    END_NS[2].fetch_add(1, Relaxed);
}

/// The parts of `ms`, largest first, those of 0.005 ms or more.
fn largest_first(names: &[&str], ms: &[f64]) -> String {
    let mut by: Vec<(usize, f64)> = ms.iter().copied().enumerate().collect();
    by.sort_by(|a, b| b.1.total_cmp(&a.1));
    by.into_iter().filter(|p| p.1 >= 0.005).map(|(i, m)| format!("{} {m:.2}", names[i])).collect::<Vec<_>>().join(", ")
}

/// For the frame line, beside [`super::split_line`].
pub(super) fn line(frames: f64) {
    let ms = |n: &AtomicU64| n.swap(0, Relaxed) as f64 / 1e6 / frames;
    let steps: Vec<f64> = STEPS_NS.iter().map(ms).collect();
    let card: Vec<f64> = CARD_NS.iter().map(ms).collect();
    let [plannings, further] = CARD_N.each_ref().map(|n| n.swap(0, Relaxed) as f64 / frames);
    let (heaps, whole) = (ms(&END_NS[0]), ms(&END_NS[1]));
    let ends = END_NS[2].swap(0, Relaxed) as f64 / frames;
    let (all_steps, all_card) = (steps.iter().sum::<f64>(), card.iter().sum::<f64>());
    if all_steps == 0.0 && all_card == 0.0 && ends == 0.0 {
        return;
    }
    tracing::info!(
        "the submitting thread's preparing split further per frame, ms: the lists' steps (of {all_steps:.1}, in order: each with \
         the refreshes done in it) {}; planning steps done on the card (of {all_card:.1}, {plannings:.1} plannings, {further:.1} \
         of them past the look whether flights are in the way) {}; at the end (of {whole:.1}, {ends:.1} submissions) {heaps:.1} \
         waiting for the heaps' records' thread, {:.1} the slots that waited for textures and the rest",
        (0..S_PARTS).map(|i| format!("{} {:.1}", S_NAMES[i], steps[i])).collect::<Vec<_>>().join(", "),
        (0..C_PARTS).map(|i| format!("{} {:.2}", C_NAMES[i], card[i])).collect::<Vec<_>>().join(", "),
        (whole - heaps).max(0.0),
    );
    let wide: Vec<String> = (0..=S_PARTS)
        .filter_map(|i| {
            let name = S_NAMES.get(i).copied().unwrap_or("other threads, or outside a preparing");
            wide_part(&WIDE[i], frames).map(|said| format!("{name}: {said}"))
        })
        .collect();
    if !wide.is_empty() {
        tracing::info!("  the work spread over threads in them per frame, ms: {}", wide.join("; "));
    }
    let kinds: Vec<f64> = KIND_NS.iter().map(ms).collect();
    let counts: Vec<f64> = KIND_N.iter().map(|n| n.swap(0, Relaxed) as f64 / frames).collect();
    let walks = WALKS[0].swap(0, Relaxed) as f64 / frames;
    let walked = ms(&WALKS[1]);
    if walks > 0.0 {
        let timed: f64 = kinds.iter().sum();
        let names: Vec<String> = (0..KINDS).map(|i| format!("{} in {:.0}", KIND_NAMES[i], counts[i])).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        tracing::info!(
            "  the lists' steps walked by kind per frame (VICTORY_STEP_KINDS=1), ms, largest first: {}; {walks:.0} walks, \
             {walked:.2} ms whole, {:.2} of it before the first step",
            largest_first(&names, &kinds),
            (walked - timed).max(0.0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind of step is told apart, and a copy or fill done on the card
    /// is that, whatever it is.
    #[test]
    fn steps_are_told_apart_by_kind() {
        let copy = Step::Copy(0x1000, 0x2000, 16);
        let fill = Step::Fill(0x1000, 0x2000, 16, None);
        assert_eq!(kind_of(&copy, || false), K_COPY);
        assert_eq!(kind_of(&fill, || false), K_FILL);
        assert_eq!(kind_of(&copy, || true), K_TAKEN);
        assert_eq!(kind_of(&fill, || true), K_TAKEN);
        let run = Step::Run(Box::new(|| {}));
        assert_eq!(kind_of(&run, || panic!("only copies and fills are asked")), K_RUN);
        assert_eq!(kind_of(&Step::Host(Box::new(|| {}), (0, 0)), || false), K_HOST);
    }

    /// Of kinds in a row only the change reads the clock; the walk's time is
    /// all in the kinds but what came before its first step.
    #[test]
    fn a_walk_is_timed_by_the_kinds_in_it() {
        let mut k = Kinds { on: Some((Instant::now(), KINDS, Instant::now())) };
        let before = KIND_N.each_ref().map(|n| n.load(Relaxed));
        let refresh_ns = KIND_NS[K_REFRESH].load(Relaxed);
        k.at(K_REFRESH);
        k.at(K_REFRESH);
        std::thread::sleep(std::time::Duration::from_millis(2));
        k.at(K_COPY);
        k.claims();
        k.end();
        let after = KIND_N.each_ref().map(|n| n.load(Relaxed));
        assert!(after[K_REFRESH] - before[K_REFRESH] >= 2);
        assert!(after[K_COPY] - before[K_COPY] >= 1);
        assert!(after[K_CLAIMS] - before[K_CLAIMS] >= 1);
        assert!(KIND_NS[K_REFRESH].load(Relaxed) - refresh_ns >= 2_000_000, "the refreshes in a row hold the sleep");
        let off = Kinds { on: None };
        off.end();
    }

    /// A planning's parts follow one another, and its last ends however it
    /// returns.
    #[test]
    fn a_planning_is_split_into_its_parts() {
        let before = CARD_NS.each_ref().map(|n| n.load(Relaxed));
        {
            let _plan = CardPlan::begin();
            card(C_IN_WAY);
            std::thread::sleep(std::time::Duration::from_millis(2));
            card(C_PLAN);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let after = CARD_NS.each_ref().map(|n| n.load(Relaxed));
        assert!(after[C_IN_WAY] - before[C_IN_WAY] >= 2_000_000);
        assert!(after[C_PLAN] - before[C_PLAN] >= 1_000_000, "the last part ends at the drop");
        // Outside a planning nothing is under way, and nothing begins.
        card(C_LIST);
        assert!(CARD_PART.get().is_none());
    }

    /// The work spread over threads is counted to the part of the preparing
    /// it was called in, and outside a preparing to the others'.
    #[test]
    fn work_spread_over_threads_goes_to_its_part() {
        use std::time::Duration;
        let before = WIDE[S_WALK].each_ref().map(|n| n.load(Relaxed));
        let mut marks = Marks::begin();
        marks.mark(S_AHEAD);
        wide_done(Duration::from_micros(3), Duration::from_micros(5), 1, 4);
        wide_done(Duration::from_micros(1), Duration::from_micros(2), 2, 2);
        marks.mark(S_WALK);
        let after = WIDE[S_WALK].each_ref().map(|n| n.load(Relaxed));
        let got: Vec<u64> = after.iter().zip(before).map(|(a, b)| a - b).collect();
        assert_eq!(got, [4_000, 7_000, 2, 3, 6]);
        marks.mark(S_LAST);
        assert!(WIDE_HERE.get().is_none(), "the preparing is over");
        let others = WIDE[S_PARTS][W_CALLS].load(Relaxed);
        wide_done(Duration::from_micros(1), Duration::ZERO, 1, 2);
        assert!(WIDE[S_PARTS][W_CALLS].load(Relaxed) > others);
        let sums = [6_000_000, 2_000_000, 4, 3, 8].map(AtomicU64::new);
        assert_eq!(
            wide_part(&sums, 2.0).as_deref(),
            Some("2 calls (4 jobs, 2 its own) 3.00 its own share, 1.00 standing for the helpers' last pieces")
        );
        assert_eq!(wide_part(&sums, 2.0), None, "taken out by the line");
    }

    #[test]
    fn parts_are_listed_largest_first() {
        assert_eq!(largest_first(&["a", "b", "c"], &[0.5, 2.0, 0.001]), "b 2.00, a 0.50");
    }
}
