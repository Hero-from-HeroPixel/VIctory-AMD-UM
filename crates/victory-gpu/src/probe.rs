//! Diagnostics: what the HOST copy of title memory that the card reads and
//! writes holds at a place in a host list.
//!
//! The console has one memory; here shaders read and write host copies of it
//! (`crate::shadow`), and what they write reaches title memory only after
//! their submission ran (the landing), if at all. Title memory cannot show
//! what the card left in a counter that is reused within two frames (the prop
//! culls' argument records, `shouldknow.md` "levels4"). A probe copies the
//! bytes of a host copy into a read-back buffer of ours AT the place of the
//! list where it is asked for (after the draw or dispatch recorded last, and
//! before the next), and hands them, with the title memory's bytes read when
//! it was asked for, to a callback once the list has run.
//!
//! The copies are recorded as the title's own buffer copies are at their
//! place (`host/place.rs`, [`HostList::copies_here`]): behind a wait for every
//! earlier command and ahead of one for every later one, out of the host
//! copy's buffer as it is (common, promoted), into a read-back buffer (always
//! a copy's destination). Nothing else the list records changes, and nothing
//! waits on the title's queue: the bytes are read when the list's read-backs
//! are ([`crate::host`] `read_backs`). The two waits order the card's work as
//! a barrier the title might have recorded there; what is drawn is the same.
//!
//! At most [`LIST_MOST`] bytes a list and [`FRAME_MOST`] a frame are copied;
//! what is asked for past that is left out and counted ([`left_out`]).

// (Built for tests without diagnostics too, where only the tests use it.)
#![cfg_attr(not(feature = "diagnostics"), allow(dead_code))]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;

use crate::host::HostList;
use crate::shadow::Shadow;

#[cfg(feature = "diagnostics")]
pub(crate) mod cull;

/// The most bytes copied in one list, and in one frame.
pub(crate) const LIST_MOST: u64 = 64 << 10;
pub(crate) const FRAME_MOST: u64 = 1 << 20;

/// Where the bytes asked for are on the card: a buffer of ours and the
/// offset in it.
pub(crate) struct Source {
    pub(crate) buffer: windows::Win32::Graphics::Direct3D12::ID3D12Resource,
    pub(crate) offset: u64,
    /// The state the buffer is in at this place of the list, if it is a
    /// buffer of ours kept in one (the indirect scratch); `None` for host
    /// copies of title memory.
    pub(crate) state: Option<D3D12_RESOURCE_STATES>,
    /// Which copy it is, for the log ([`said`]).
    pub(crate) said: String,
}

impl Source {
    /// `len` bytes at title `address` of host copy `shadow`; `None` if they
    /// are not all in it.
    pub(crate) fn of(shadow: &Arc<Shadow>, address: u64, len: u64) -> Option<Source> {
        shadow.offset_in(address)?;
        if shadow.left(address) < len {
            return None;
        }
        Some(Source { buffer: shadow.buffer.clone(), offset: shadow.offset(address), state: None, said: said(shadow, address, len) })
    }
}

/// What to copy: a label for the log, the title range, and where it is on
/// the card (`None`: nowhere, said as such).
pub(crate) struct Ask {
    pub(crate) label: String,
    pub(crate) address: u64,
    pub(crate) len: u32,
    pub(crate) from: Option<Source>,
}

/// What a probe found for an [`Ask`].
pub(crate) struct Got {
    pub(crate) label: String,
    pub(crate) address: u64,
    /// Title memory's bytes when it was asked for (zeros where it has none).
    pub(crate) title: Vec<u8>,
    /// The host copy's bytes at the list's place, or why there are none.
    pub(crate) card: Result<Vec<u8>, &'static str>,
    /// Which host copy ([`said`]).
    pub(crate) said: String,
}

/// Probes recorded in a list, said when it has run ([`land`]).
pub(crate) struct Pending {
    buffer: Option<ID3D12Resource>,
    got: Vec<(Got, Option<u64>)>,
    then: Option<Box<dyn FnOnce(Vec<Got>) + Send>>,
}

/// Since the start: asks left out for the budgets, and their bytes.
static LEFT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Asks left out so far for the budgets, and their bytes.
pub(crate) fn left_out() -> (u64, u64) {
    (LEFT[0].load(Ordering::Relaxed), LEFT[1].load(Ordering::Relaxed))
}

/// The frame bytes were last counted for, and the bytes of it.
static FRAME: std::sync::Mutex<(u64, u64)> = std::sync::Mutex::new((u64::MAX, 0));

/// Whether `len` more bytes fit with `list` and `frame` bytes copied so far.
fn admit(list: u64, frame: u64, len: u64) -> Result<(), &'static str> {
    if list + len > LIST_MOST {
        Err("left out (64 KiB a list)")
    } else if frame + len > FRAME_MOST {
        Err("left out (1 MiB a frame)")
    } else {
        Ok(())
    }
}

/// Copies what `asks` name, at this place of `list`, and gives `then` what
/// was found once the list has run (not at all if it never runs).
pub(crate) fn take(list: &HostList, asks: Vec<Ask>, then: impl FnOnce(Vec<Got>) + Send + 'static) {
    let now = crate::frame::current();
    let mut used = list.probed();
    let mut copies: Vec<(ID3D12Resource, u64, u64, u64, Option<D3D12_RESOURCE_STATES>)> = Vec::new();
    let mut got = Vec::with_capacity(asks.len());
    let mut total = 0u64;
    {
        let mut frame = FRAME.lock().unwrap_or_else(|e| e.into_inner());
        if frame.0 != now {
            *frame = (now, 0);
        }
        for ask in asks {
            let len = u64::from(ask.len);
            let mut title = vec![0u8; ask.len as usize];
            if ask.address != 0 {
                crate::host::copy_mapped(title.as_mut_ptr(), ask.address as *const u8, title.len(), false);
            }
            let (card, at, said) = match ask.from {
                None => (Err("no host copy"), None, String::new()),
                Some(from) => match admit(used, frame.1, len) {
                    Err(why) => {
                        LEFT[0].fetch_add(1, Ordering::Relaxed);
                        LEFT[1].fetch_add(len, Ordering::Relaxed);
                        (Err(why), None, from.said)
                    }
                    Ok(()) => {
                        // (On 16 bytes: nothing needs it, it reads better.)
                        let at = total.next_multiple_of(16);
                        total = at + len;
                        used += len;
                        frame.1 += len;
                        copies.push((from.buffer, from.offset, at, len, from.state));
                        (Ok(Vec::new()), Some(at), from.said)
                    }
                },
            };
            got.push((Got { label: ask.label, address: ask.address, title, card, said }, at));
        }
    }
    let mut buffer = None;
    if !copies.is_empty() {
        let made = crate::host::host().and_then(|host| host.read_back_buffer(total.next_multiple_of(256)));
        let recorded = made.as_ref().is_some_and(|to| {
            crate::host::name(to, || "probe of host copies".to_owned());
            let named: Vec<_> = copies.iter().map(|(b, offset, at, len, state)| (b, *offset, *at, *len, *state)).collect();
            list.copies_here(to, &named)
        });
        if recorded {
            buffer = made;
        } else {
            for (g, at) in &mut got {
                if at.take().is_some() {
                    g.card = Err("no read-back buffer");
                }
            }
        }
    }
    let pending = Pending { buffer, got, then: Some(Box::new(then)) };
    list.probe_pending(pending, total);
}

/// Once the list has run: the bytes the copies put into the read-back
/// buffer go to the probe's callback.
pub(crate) fn land(mut pending: Pending) {
    if let Some(buffer) = &pending.buffer {
        let mut data = std::ptr::null_mut();
        // SAFETY: our read-back buffer, written by the list that has run;
        // each copy's bytes lie inside it (`take` made it to hold them all).
        unsafe {
            if buffer.Map(0, None, Some(&mut data)).is_ok() && !data.is_null() {
                for (g, at) in &mut pending.got {
                    if let (Some(at), Ok(bytes)) = (*at, &mut g.card) {
                        let from = data.cast::<u8>().cast_const().add(at as usize);
                        *bytes = std::slice::from_raw_parts(from, g.title.len()).to_vec();
                    }
                }
                buffer.Unmap(0, None);
            } else {
                for (g, at) in &mut pending.got {
                    if at.is_some() {
                        g.card = Err("read-back buffer not mapped");
                    }
                }
            }
        }
    }
    let got = pending.got.drain(..).map(|(g, _)| g).collect();
    if let Some(then) = pending.then.take() {
        then(got);
    }
}

/// Which host copy `shadow` is, for `len` bytes at `address` in it: its
/// number, kind ([`crate::shadow::holders`]), title range and where it is,
/// and the other copies that hold the same bytes, if any: a write through
/// one of them is not in the others until it has come back through title
/// memory.
pub(crate) fn said(shadow: &Shadow, address: u64, len: u64) -> String {
    let holders = crate::shadow::holders(address, len);
    let kind = holders.iter().find(|h| h.0.id() == shadow.id()).map_or("?", |h| h.1);
    let (start, bytes) = shadow.span();
    let place = if shadow.in_place() {
        " in place"
    } else if shadow.carded() {
        " on the card"
    } else {
        ""
    };
    let mut said = format!("#{} {kind} {start:#x}+{bytes:#x}{place}", shadow.id());
    let others: Vec<String> = holders
        .iter()
        .filter(|h| h.0.id() != shadow.id())
        .map(|(s, kind)| format!("#{} {kind} {:#x}+{:#x}", s.id(), s.span().0, s.span().1))
        .collect();
    if !others.is_empty() {
        said += &format!(" (ALSO IN {})", others.join(", "));
    }
    said
}

/// The dwords of `bytes` (whole ones).
pub(crate) fn dwords(bytes: &[u8]) -> Vec<u32> {
    bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source of our own: `buffer` at `offset`, in `state` there if any.
    fn ours(buffer: &ID3D12Resource, offset: u64, state: Option<D3D12_RESOURCE_STATES>) -> Option<Source> {
        Some(Source { buffer: buffer.clone(), offset, state, said: "test".to_owned() })
    }

    #[test]
    fn the_budgets_leave_out_what_is_past_them() {
        assert_eq!(admit(0, 0, LIST_MOST), Ok(()));
        assert!(admit(1, 0, LIST_MOST).is_err());
        assert!(admit(0, FRAME_MOST - 16, 32).is_err());
        assert_eq!(admit(LIST_MOST - 32, FRAME_MOST - 32, 32), Ok(()));
    }

    /// A probe of a known host buffer gives its bytes once the list has run,
    /// with the "title" bytes read when it was asked for. Of a buffer on the
    /// card, a probe before a copy into it finds what was there and one after
    /// the copy what it put: the bytes at the probe's place in the list. A
    /// buffer with a state goes back to it (the copy after the probes needs
    /// it; the debug layer, when on, finds nothing wrong).
    #[test]
    fn a_probe_gives_a_host_buffer_at_its_place_in_the_list() {
        let Some(host) = crate::host::host() else {
            return;
        };
        let _ = host.log_messages();
        let Ok(list) = host.new_list() else {
            return;
        };
        let (Some((shared, data)), Some((upload, up))) = (host.shared_buffer(1 << 16), host.upload_buffer(1 << 16)) else {
            return;
        };
        let Some(card) = host.uav_buffer(1 << 16) else {
            return;
        };
        let title: Vec<u8> = (0..64u8).collect();
        // SAFETY: mapped buffers of ours of 64 KiB.
        unsafe {
            std::ptr::write_bytes(data, 0x11, 1 << 16);
            std::ptr::write_bytes(up, 0x22, 1 << 16);
        }
        let found: Arc<std::sync::Mutex<Vec<Vec<Got>>>> = Arc::default();
        let keep = |found: &Arc<std::sync::Mutex<Vec<Vec<Got>>>>| {
            let found = found.clone();
            move |got| found.lock().unwrap().push(got)
        };
        let asks = vec![
            Ask { label: "shared".into(), address: title.as_ptr() as u64 + 8, len: 32, from: ours(&shared, 256, None) },
            Ask { label: "nowhere".into(), address: 0, len: 4, from: None },
        ];
        take(&list, asks, keep(&found));
        let dest = Some(D3D12_RESOURCE_STATE_COPY_DEST);
        let card_at = |offset: u64| vec![Ask { label: format!("card {offset}"), address: 0, len: 16, from: ours(&card, offset, dest) }];
        // SAFETY: an open list; live buffers of ours, ranges inside them.
        unsafe {
            list.list.ResourceBarrier(&[crate::host::transition(&card, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST)]);
            list.list.CopyBufferRegion(&card, 0, &upload, 0, 4096);
        }
        take(&list, card_at(1024), keep(&found));
        take(&list, card_at(8192), keep(&found));
        // SAFETY: as above; the probes left the buffer in COPY_DEST.
        unsafe {
            list.list.CopyBufferRegion(&card, 8192, &upload, 0, 4096);
        }
        take(&list, card_at(8192), keep(&found));
        // SAFETY: as above.
        unsafe {
            list.list.ResourceBarrier(&[crate::host::transition(&card, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON)]);
        }
        assert_eq!(list.probed(), 32 + 16 * 3);
        list.close();
        assert_eq!(host.log_messages(), None, "the debug layer found an error");
        host.execute(&[&list]);
        let found = std::mem::take(&mut *found.lock().unwrap());
        assert_eq!(found.len(), 4, "every probe is said once the list has run");
        let first = &found[0];
        assert_eq!(first[0].title, title[8..40]);
        assert_eq!(first[0].card.as_deref(), Ok(&[0x11u8; 32][..]));
        assert_eq!(first[1].card, Err("no host copy"));
        assert_eq!(found[1][0].card.as_deref(), Ok(&[0x22u8; 16][..]), "the copy ahead of the probe is in what it found");
        // (A committed buffer is made zeroed.)
        assert_eq!(found[2][0].card.as_deref(), Ok(&[0u8; 16][..]), "the copy behind the probe is not");
        assert_eq!(found[3][0].card.as_deref(), Ok(&[0x22u8; 16][..]));
        list.reset();
        assert_eq!(list.probed(), 0, "a reset list has probed nothing");
    }

    /// What is past the list's budget is left out, said so, and counted.
    #[test]
    fn a_list_copies_at_most_its_budget() {
        let Some(host) = crate::host::host() else {
            return;
        };
        let Ok(list) = host.new_list() else {
            return;
        };
        let Some((shared, _)) = host.shared_buffer(LIST_MOST * 2) else {
            return;
        };
        let half = (LIST_MOST / 2 + 16) as u32;
        let before = left_out();
        let found: Arc<std::sync::Mutex<Vec<Got>>> = Arc::default();
        let into = found.clone();
        let asks = (0..2).map(|i| Ask { label: format!("{i}"), address: 0, len: half, from: ours(&shared, 0, None) }).collect();
        take(&list, asks, move |got| *into.lock().unwrap() = got);
        list.close();
        host.execute(&[&list]);
        let found = found.lock().unwrap();
        assert!(found[0].card.is_ok());
        assert_eq!(found[1].card, Err("left out (64 KiB a list)"));
        let after = left_out();
        assert!(after.0 > before.0 && after.1 >= before.1 + u64::from(half));
        list.reset();
    }
}
