//! Small cuts to the submitting thread's own work, each behind a switch of
//! its own, off unless set to `1` (new here and not yet measured on this
//! card), and each on and off within one run with `VICTORY_AB=<s>,<switch>`
//! (diagnostics builds):
//!
//! - `VICTORY_RETIRE_ONCE`: a resource retired again by the same thread with
//!   the same number is let go at once ([`retired_already`]);
//! - `VICTORY_CARD_DIRTY_LIST`: the copies in the card's memory that changed
//!   are looked up on a list, not by a walk over all of them
//!   (`crate::shadow::card_dirty`);
//! - `VICTORY_KNOWN_FIRST`: of a big flush of refreshes, those known to copy
//!   nothing are told apart first, and only the others spread ([`known_apart`]);
//! - `VICTORY_PRESIZE`: two collections that grew an element at a time are
//!   sized once ([`presize`]);
//! - `VICTORY_RESET_ASIDE`: the landed lists are reset by the helper thread
//!   alone, not also by the submitting thread after each send ([`reset_aside`]).
//!
//! What each saves is the same work not done or done elsewhere; none changes
//! what is copied, drawn or kept.

use std::sync::Arc;
#[cfg(feature = "diagnostics")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::shadow::Shadow;

/// A switch that is off unless its variable is `1`; with `VICTORY_AB` naming
/// it (diagnostics builds), on and off while the title runs.
macro_rules! asked_for {
    ($name:literal) => {{
        static ASKED: std::sync::OnceLock<Result<bool, u32>> = std::sync::OnceLock::new();
        let asked = ASKED.get_or_init(|| {
            #[cfg(feature = "diagnostics")]
            if let Some(bit) = crate::ab::bit($name) {
                return Err(bit);
            }
            Ok(std::env::var_os($name).is_some_and(|v| v == "1"))
        });
        match *asked {
            Ok(on) => on,
            #[cfg(feature = "diagnostics")]
            Err(bit) => crate::ab::on(bit),
            #[cfg(not(feature = "diagnostics"))]
            Err(_) => false,
        }
    }};
}

/// Whether a resource retired again by the same thread with the same number
/// as the one it retired last is let go at once instead of queued again
/// (`VICTORY_RETIRE_ONCE=1`; off by default).
///
/// A slot of the heaps that is pointed at another resource retires the one
/// it showed before ([`crate::host::retire_resource`]), and when many slots
/// move off the same buffer (the card's copies of title memory) that is the
/// same object again and again, each time one more entry behind the lock of
/// the thread's part of the queue and one more reference to let go at the
/// burial. Elsewhere this was 11,000 entries a frame and 1.4 ms a frame of
/// the submitting thread's, most of it waiting for that lock.
///
/// Why it is safe: see [`retired_already`].
pub(crate) fn retire_once() -> bool {
    asked_for!("VICTORY_RETIRE_ONCE")
}

/// [`retire_once`]: whether `(raw, number)` is what this thread queued last
/// (`last`), which then holds it.
///
/// When it is, the reference queued then is still queued now, so the object
/// is alive and `raw` is the same object, not a new one made at the address
/// of one let go meanwhile: an entry numbered `number` is let go only by a
/// burial at a finished number of at least `number` plus the bury lag, and
/// submissions finish after they start, so after that burial every retire
/// is numbered above `number` (the started number it is given only grows,
/// and with a lag of 0 such an object is let go at once before it gets
/// here). The queued reference is let go by the same burial that would have
/// let go of this one (same number), so dropping this one now leaves the
/// object alive exactly as long; the drop is a count going down, never the
/// object's release.
pub(crate) fn retired_already(last: &std::cell::Cell<(usize, u64)>, raw: usize, number: u64) -> bool {
    let same = last.get() == (raw, number);
    last.set((raw, number));
    same
}

/// [`retired_already`] with the calling thread's last retire; false on a
/// thread whose locals are gone.
pub(crate) fn retired_again(raw: usize, number: u64) -> bool {
    thread_local! {
        static LAST: std::cell::Cell<(usize, u64)> = const { std::cell::Cell::new((0, 0)) };
    }
    let again = LAST.try_with(|last| retired_already(last, raw, number)).unwrap_or(false);
    #[cfg(feature = "diagnostics")]
    STATS[usize::from(again)].fetch_add(1, Relaxed);
    again
}

/// Whether [`crate::shadow::card_dirty`] takes the copies in the card's
/// memory that changed from a list of them (`VICTORY_CARD_DIRTY_LIST=1`;
/// off by default) rather than from a walk over every such copy.
///
/// A copy is put on the list when its mark of a change goes from unset to
/// set, which is the one place a change to it is noted, so the list holds
/// every copy the walk would take, with the same ranges. Elsewhere the walk
/// at each submission found few copies changed and cost 1.9 ms a frame of
/// the submitting thread; here there are fewer such copies (those of 2 MiB
/// and more), so less to gain.
pub(crate) fn card_dirty_list() -> bool {
    asked_for!("VICTORY_CARD_DIRTY_LIST")
}

/// Whether a flush of many refreshes first tells apart, on the kept threads
/// in pieces of 64, those known to copy nothing, and then spreads only the
/// others (`VICTORY_KNOWN_FIRST=1`; off by default). Without it each thread
/// looks at one and refreshes it if it must, mixed.
///
/// Most of a big flush is looks that find nothing (7,121 of 8,202 refreshes
/// a frame here): each took its number from the counter all the threads
/// share, and the looks read the journal while the refreshes beside them
/// wrote it. Elsewhere this cost 0.65 ms a frame of the submitting thread's
/// and 1.5 ms of the kept threads'.
///
/// Nothing else changes: the same spans are asked about ahead, before the
/// looks, as before; the same are refreshed; no flush is added. Mixed, the
/// looks and the refreshes of other copies already came in any order on the
/// threads, all looks first among them.
pub(crate) fn known_first() -> bool {
    asked_for!("VICTORY_KNOWN_FIRST")
}

/// Whether two collections that grew an element at a time are sized once
/// (`VICTORY_PRESIZE=1`; off by default): a range of the write watch's
/// journal ([`crate::watch`]'s `Notes::range`, on every refresh's thread)
/// and what the steps of a submission do (`card_steps`' `does_of`).
/// Elsewhere 1.2 ms a frame of all threads' and 0.3 ms of the submitting
/// thread's went to reallocating them.
pub(crate) fn presize() -> bool {
    asked_for!("VICTORY_PRESIZE")
}

/// Whether the landed lists are reset by the helper thread only
/// (`VICTORY_RESET_ASIDE=1`; off by default), not also by the submitting
/// thread at the end of each submission sent ahead.
///
/// Each landing already hands them to the helper (it is poked, or settled
/// them itself), and both ran the same `land`, which takes only lists whose
/// flight and a bury lag more have landed: which thread resets them does
/// not change which are reset, or when they may be. Lists that wait for the
/// helper meanwhile are not in the pool yet: a list wanted then is made
/// anew, as when the pool is empty. Only with the helper there.
pub(crate) fn reset_aside() -> bool {
    asked_for!("VICTORY_RESET_ASIDE")
}

/// Of `spans` (copy, from, to), those not known to copy nothing
/// ([`Shadow::nothing_new`]), in their order, told apart on the kept threads
/// in pieces of 64 ([`known_first`]).
pub(crate) fn known_apart(spans: Vec<(Arc<Shadow>, usize, usize)>) -> Vec<(Arc<Shadow>, usize, usize)> {
    let (started, all) = (std::time::Instant::now(), spans.len());
    let rest = known_apart_by(spans, |(shadow, from, to)| shadow.nothing_new(*from, *to - *from));
    let told = all - rest.len();
    crate::critical::refresh_part(2, started);
    crate::critical::refresh_count(3, told);
    #[cfg(feature = "diagnostics")]
    {
        // (Counted with those the looks beside find, as before.)
        super::FLUSHES[2].fetch_add(told as u64, Relaxed);
        STATS[2].fetch_add(told as u64, Relaxed);
    }
    rest
}

/// [`known_apart`] with the look `known`.
fn known_apart_by<T: Clone + Send + Sync + 'static>(spans: Vec<T>, known: impl Fn(&T) -> bool + Send + Sync + 'static) -> Vec<T> {
    // A piece of work is some dozens of them: one each was mostly the
    // counter they are taken by.
    const PART: usize = 64;
    let all = spans.len();
    let spans = Arc::new(spans);
    let same: Arc<Vec<AtomicBool>> = Arc::new((0..all).map(|_| AtomicBool::new(false)).collect());
    {
        let (spans, same) = (spans.clone(), same.clone());
        crate::shadow::wide_each(all.div_ceil(PART), move |part| {
            for i in part * PART..((part + 1) * PART).min(spans.len()) {
                if known(&spans[i]) {
                    same[i].store(true, Relaxed);
                }
            }
        });
    }
    // (`wide_each` returns when every piece is done: the flags are all in.)
    // (Nothing else holds them by then; a copy each if something did.)
    let rest: Vec<T> = match Arc::try_unwrap(spans) {
        Ok(spans) => spans.into_iter().zip(same.iter()).filter(|(_, same)| !same.load(Relaxed)).map(|(s, _)| s).collect(),
        Err(spans) => spans.iter().zip(same.iter()).filter(|(_, same)| !same.load(Relaxed)).map(|(s, _)| s.clone()).collect(),
    };
    rest
}

/// Since the last frame line: resources queued to wait for submissions to
/// finish ([`retired_again`] asked), of them let go at once as retired
/// already; refreshes set aside first as known to copy nothing
/// ([`known_apart`]); copies' refreshes done (asked about or copied); copies
/// in the card's memory looked at for changes, the takings and their
/// nanoseconds; landed lists' resets on the submitting thread, their
/// nanoseconds, and those left to the helper; preludes recorded.
#[cfg(feature = "diagnostics")]
static STATS: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];

/// Diagnostics: a copy's refresh was done ([`STATS`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn refreshed() {
    STATS[3].fetch_add(1, Relaxed);
}

/// Diagnostics: a taking of the changed copies in the card's memory looked at
/// `looked` copies in `ns` nanoseconds ([`STATS`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn card_dirty_taken(looked: usize, ns: u64) {
    STATS[4].fetch_add(looked as u64, Relaxed);
    STATS[5].fetch_add(1, Relaxed);
    STATS[6].fetch_add(ns, Relaxed);
}

/// Diagnostics: the submitting thread reset landed lists for `ns`
/// nanoseconds, or (`ns` is `None`) left them to the helper ([`STATS`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn landed_on_lane(ns: Option<u64>) {
    match ns {
        Some(ns) => {
            STATS[7].fetch_add(1, Relaxed);
            STATS[8].fetch_add(ns, Relaxed);
        }
        None => {
            STATS[9].fetch_add(1, Relaxed);
        }
    }
}

/// Diagnostics: a prelude was recorded ([`STATS`]).
#[cfg(feature = "diagnostics")]
pub(crate) fn prelude_recorded() {
    STATS[10].fetch_add(1, Relaxed);
}

/// The line of these cuts, per frame.
#[cfg(feature = "diagnostics")]
pub(super) fn line(frames: f64) {
    let s: Vec<f64> = STATS.iter().map(|n| n.swap(0, Relaxed) as f64 / frames).collect();
    let on = |on: bool| if on { "on" } else { "off" };
    tracing::info!(
        "the submitting thread's small cuts per frame: {:.0} resources retired to wait, {:.0} more let go at once as retired \
         already (VICTORY_RETIRE_ONCE is {}); {:.0} refreshes set aside first as known to copy nothing (VICTORY_KNOWN_FIRST \
         is {}), {:.0} copies' refreshes done; {:.0} copies in the card's memory looked at for changes in {:.0} takings, {:.2} ms \
         (VICTORY_CARD_DIRTY_LIST is {}); landed lists reset by the submitting thread {:.0} times, {:.2} ms, left to the \
         helper {:.0} times (VICTORY_RESET_ASIDE is {}); {:.0} preludes recorded; VICTORY_PRESIZE is {}",
        s[0],
        s[1],
        on(retire_once()),
        s[2],
        on(known_first()),
        s[3],
        s[4],
        s[5],
        s[6] / 1e6,
        on(card_dirty_list()),
        s[7],
        s[8] / 1e6,
        s[9],
        on(reset_aside()),
        s[10],
        on(presize()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `VICTORY_RETIRE_ONCE`: only the same object with the same number is
    /// let go at once; another object, or a later number, is queued.
    #[test]
    fn retired_again_with_the_same_number() {
        let last = std::cell::Cell::new((0, 0));
        assert!(!retired_already(&last, 0x1000, 7));
        assert!(retired_already(&last, 0x1000, 7));
        assert!(retired_already(&last, 0x1000, 7));
        assert!(!retired_already(&last, 0x1000, 8));
        assert!(!retired_already(&last, 0x2000, 8));
        assert!(!retired_already(&last, 0x1000, 8));
        assert!(retired_already(&last, 0x1000, 8));
    }

    /// The safety of `VICTORY_RETIRE_ONCE`, on a model of the queue with the
    /// same numbers and burial as `crate::host`'s: objects at a few
    /// addresses, an address used again only once its object is gone, the
    /// card finishing submissions in order behind those started, for lags
    /// of 0 to 3. Whenever [`retired_already`] lets a reference go at once,
    /// a reference of the same object with the same number is still queued
    /// (so the object lives as long as before, and is the same object).
    #[test]
    fn a_reference_let_go_at_once_leaves_one_queued_with_the_same_number() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut random = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for lag in 0..4u64 {
            let (mut started, mut finished, mut queued_title) = (0u64, 0u64, 0u64);
            // Per address: the object there (a generation, 0 for none) and the
            // slots' references to it (those retired are in the queue).
            let mut objects: Vec<(u64, u32)> = vec![(0, 0); 2];
            let mut next_generation = 1;
            // (number, address, generation)
            let mut queue: Vec<(u64, usize, u64)> = Vec::new();
            let alive = |objects: &[(u64, u32)], queue: &[(u64, usize, u64)], address: usize| {
                let (generation, held) = objects[address];
                generation != 0 && (held > 0 || queue.iter().any(|q| q.1 == address && q.2 == generation))
            };
            let last = std::cell::Cell::new((usize::MAX, 0));
            let (mut let_go, mut reused, mut last_generation) = (0, 0, 0);
            for _ in 0..400_000 {
                // (Mostly the one address, so that a new object there often
                // follows the one retired last.)
                let address = usize::from(random(10) == 0);
                match random(13) {
                    // The title makes a submission the host has not begun.
                    0 | 1 => queued_title += 1,
                    // The host begins one.
                    2 | 3 if queued_title > 0 => {
                        queued_title -= 1;
                        started += 1;
                    }
                    // The card finishes one; the burial.
                    4..=6 if finished < started => {
                        finished += 1;
                        let finished = finished.saturating_sub(lag);
                        queue.retain(|&(at, ..)| at > finished);
                    }
                    // A slot is pointed at the object there, or at a new one
                    // made at that address once the one before is gone.
                    // (One only the queue holds is never pointed at again.)
                    7 | 8 => {
                        if !alive(&objects, &queue, address) {
                            objects[address] = (next_generation, 0);
                            next_generation += 1;
                        } else if objects[address].1 == 0 {
                            continue;
                        }
                        objects[address].1 += 1;
                    }
                    // A slot lets go of its reference: retired.
                    _ if objects[address].1 > 0 => {
                        let generation = objects[address].0;
                        objects[address].1 -= 1;
                        let number = started + queued_title;
                        if lag == 0 && number <= finished {
                            continue;
                        }
                        // An object at the address of the one retired last,
                        // made after that one was gone: told apart by the
                        // number alone.
                        if last.get().0 == address && last_generation != generation {
                            assert_ne!(last.get().1, number, "lag {lag}: a new object at the same address with the same number");
                            reused += 1;
                        }
                        last_generation = generation;
                        if retired_already(&last, address, number) {
                            assert!(
                                queue.contains(&(number, address, generation)),
                                "lag {lag}: let go at once with no reference of the same object and number queued"
                            );
                            let_go += 1;
                            continue;
                        }
                        queue.push((number, address, generation));
                    }
                    _ => {}
                }
            }
            assert!(let_go > 100, "lag {lag}: the model let go of only {let_go} at once");
            assert!(reused > 10, "lag {lag}: the model made only {reused} objects again at the address retired last");
        }
    }

    /// `VICTORY_KNOWN_FIRST`: what is left is exactly what the look does not
    /// know, in the order given, for flushes of any size around the pieces.
    #[test]
    fn known_apart_keeps_those_not_known_in_their_order() {
        for n in [0usize, 1, 63, 64, 65, 257, 1000, 8202] {
            let spans: Vec<usize> = (0..n).collect();
            let known = |i: &usize| i % 7 != 3 && i % 11 != 0;
            let rest = known_apart_by(spans.clone(), known);
            let wanted: Vec<usize> = spans.into_iter().filter(|i| !known(i)).collect();
            assert_eq!(rest, wanted, "{n} spans");
        }
    }

    /// The switches are off with nothing set.
    #[test]
    fn the_cuts_are_off_unless_asked_for() {
        for name in ["VICTORY_RETIRE_ONCE", "VICTORY_CARD_DIRTY_LIST", "VICTORY_KNOWN_FIRST", "VICTORY_PRESIZE", "VICTORY_RESET_ASIDE"] {
            if std::env::var_os(name).is_some() || std::env::var_os("VICTORY_AB").is_some() {
                return;
            }
        }
        assert!(!retire_once() && !card_dirty_list() && !known_first() && !presize() && !reset_aside());
    }
}
