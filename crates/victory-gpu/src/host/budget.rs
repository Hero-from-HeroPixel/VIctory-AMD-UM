//! Host lists' mapped indirect-work budgets as 256-byte slots of shared
//! buffers (`VICTORY_BUDGET_PACK=1`; off: a committed buffer of its own per
//! list, as before). After victory-memory-stack 0023 (skornuta).
//!
//! A budget is 256 bytes, and each list made a committed write-back buffer of
//! its own for it, which takes 64 KiB of the PC's commit: with about 1,500
//! host lists alive late in a run, some 95 MB. With the switch a budget is a
//! slot of a 64 KiB buffer, zeroed when taken, and given back behind the
//! submissions running when its list goes ([`super::retire`]).
//!
//! Only the mapped words are packed. Shaders reach them by address (a root
//! view: no barrier names the buffer), and with the card's copy of the budget
//! (`super::card_budget`) the list's end copies the card's notes into them
//! (implicit promotion, bytes of their own). The card's copy, which the list
//! moves between states with barriers, stays a buffer of its own.

use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// Whether budgets are packed (`VICTORY_BUDGET_PACK=1`; off).
fn pack() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_BUDGET_PACK").is_some_and(|v| v == "1"))
}

/// A budget's bytes, and those of one shared buffer.
pub(super) const SLOT: u64 = 256;
const SLAB: u64 = 64 << 10;

/// Shared buffers (each with what stands for its mapping) and their free
/// slots (buffer, offset). Buffers are never let go: a few of them hold the
/// budgets of every list a run has.
struct Slabs<B> {
    buffers: Vec<(B, usize)>,
    free: Vec<(usize, u64)>,
}

impl<B> Slabs<B> {
    const fn new() -> Self {
        Slabs { buffers: Vec::new(), free: Vec::new() }
    }

    /// A free slot: (buffer, offset). With none free a buffer is made
    /// (`make`, its mapping) and cut into slots, taken from its start.
    fn take(&mut self, make: impl FnOnce() -> Option<(B, usize)>) -> Option<(usize, u64)> {
        if self.free.is_empty() {
            let made = make()?;
            let at = self.buffers.len();
            self.buffers.push(made);
            self.free.extend((0..SLAB / SLOT).rev().map(|k| (at, k * SLOT)));
        }
        self.free.pop()
    }

    /// A slot no list uses any more.
    fn give(&mut self, slab: usize, offset: u64) {
        self.free.push((slab, offset));
    }
}

static SLABS: Mutex<Slabs<ID3D12Resource>> = Mutex::new(Slabs::new());

/// A host list's mapped indirect-work budget: its buffer, the offset of its
/// words there, their mapping, and for a packed one the slot it gives back.
pub(super) struct Budget {
    buffer: ID3D12Resource,
    offset: u64,
    data: usize,
    _slot: Option<Slot>,
}

/// A slot of [`SLABS`]: given back when dropped, behind the submissions
/// running then.
struct Slot(usize, u64);

/// Gives a slot back when dropped ([`super::retire`] drops it once the
/// submissions running at the list's end have finished).
struct Free(usize, u64);

impl Drop for Free {
    fn drop(&mut self) {
        SLABS.lock().unwrap_or_else(|e| e.into_inner()).give(self.0, self.1);
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        super::retire(Free(self.0, self.1));
    }
}

impl Budget {
    pub(super) fn new() -> Option<Budget> {
        if !pack() {
            let (buffer, data) = super::host()?.shared_buffer(SLOT)?;
            return Some(Budget { buffer, offset: 0, data: data as usize, _slot: None });
        }
        let mut slabs = SLABS.lock().unwrap_or_else(|e| e.into_inner());
        let (slab, offset) = slabs.take(|| {
            let (buffer, data) = super::host()?.shared_buffer(SLAB)?;
            super::name(&buffer, || "indirect budgets".into());
            Some((buffer, data as usize))
        })?;
        let (buffer, data) = (slabs.buffers[slab].0.clone(), slabs.buffers[slab].1 + offset as usize);
        drop(slabs);
        // A slot given back holds its last list's words: zeroed, as a new
        // buffer is.
        // SAFETY: the slot's 256 mapped bytes, ours alone now (its last
        // list's submissions ran before it was given back).
        unsafe { std::ptr::write_bytes(data as *mut u8, 0, SLOT as usize) };
        Some(Budget { buffer, offset, data, _slot: Some(Slot(slab, offset)) })
    }

    /// The buffer the words are in, and their offset there.
    pub(super) fn buffer(&self) -> (&ID3D12Resource, u64) {
        (&self.buffer, self.offset)
    }

    /// The words' mapping.
    pub(super) fn data(&self) -> usize {
        self.data
    }

    /// The words' address on the card.
    pub(super) fn gpu(&self) -> u64 {
        // SAFETY: a live buffer.
        unsafe { self.buffer.GetGPUVirtualAddress() + self.offset }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two budgets taken one after the other lie in one buffer and do not
    /// overlap; a slot given back is the next one taken, before any new
    /// buffer is made; a buffer is made only when all its slots are taken.
    #[test]
    fn budgets_share_buffers_without_overlap_and_come_back() {
        let mut slabs = Slabs::<()>::new();
        let made = std::cell::Cell::new(0usize);
        let make = || {
            made.set(made.get() + 1);
            Some(((), 0x1000_0000 * made.get()))
        };
        let a = slabs.take(make).unwrap();
        let b = slabs.take(make).unwrap();
        assert_eq!(made.get(), 1);
        assert_eq!(a.0, b.0);
        assert!(a.1 + SLOT <= b.1 || b.1 + SLOT <= a.1, "{a:?} {b:?}");
        assert!(a.1 % SLOT == 0 && b.1 % SLOT == 0 && a.1 + SLOT <= SLAB && b.1 + SLOT <= SLAB);
        // Given back (its list went): taken again first.
        slabs.give(a.0, a.1);
        assert_eq!(slabs.take(make), Some(a));
        // Every slot of the buffer distinct, and the next buffer made only
        // past them.
        let mut taken = vec![a, b];
        while taken.len() < (SLAB / SLOT) as usize {
            taken.push(slabs.take(make).unwrap());
        }
        assert_eq!(made.get(), 1);
        let mut offsets: Vec<u64> = taken.iter().map(|t| t.1).collect();
        offsets.sort_unstable();
        offsets.dedup();
        assert_eq!(offsets.len(), (SLAB / SLOT) as usize);
        let next = slabs.take(make).unwrap();
        assert_eq!((made.get(), next), (2, (1, 0)));
    }

    /// What a list's slot leaves behind it when the submissions running at
    /// its end are done ([`Free`]) is a free slot of the shared buffers.
    #[test]
    fn a_slot_let_go_is_free_again() {
        drop(Free(usize::MAX, 512));
        let mut slabs = SLABS.lock().unwrap_or_else(|e| e.into_inner());
        let at = slabs.free.iter().position(|&f| f == (usize::MAX, 512));
        assert!(at.is_some());
        slabs.free.retain(|&f| f != (usize::MAX, 512));
    }

    /// On the card: two packed budgets' words in one buffer at distinct
    /// addresses 256 bytes apart at least, zeroed, and writable through
    /// their mappings without touching each other.
    #[test]
    fn packed_budgets_on_the_card_do_not_overlap() {
        let Some(host) = super::super::host() else { return };
        let mut slabs = Slabs::<ID3D12Resource>::new();
        let make = || {
            let (buffer, data) = host.shared_buffer(SLAB)?;
            Some((buffer, data as usize))
        };
        let (Some(a), Some(b)) = (slabs.take(make), slabs.take(make)) else { return };
        assert_eq!(a.0, b.0);
        let (buffer, data) = (&slabs.buffers[a.0].0, slabs.buffers[a.0].1);
        // SAFETY: a live buffer.
        let base = unsafe { buffer.GetGPUVirtualAddress() };
        let (ga, gb) = (base + a.1, base + b.1);
        assert!(ga.abs_diff(gb) >= SLOT && ga % 4 == 0 && gb % 4 == 0);
        // SAFETY: the buffer's mapping of SLAB bytes; both slots inside it.
        unsafe {
            let (pa, pb) = ((data + a.1 as usize) as *mut u8, (data + b.1 as usize) as *mut u8);
            std::ptr::write_bytes(pa, 0xa5, SLOT as usize);
            std::ptr::write_bytes(pb, 0, SLOT as usize);
            assert!((0..SLOT as usize).all(|k| pb.add(k).read() == 0));
            assert!((0..SLOT as usize).all(|k| pa.add(k).read() == 0xa5));
        }
    }
}
