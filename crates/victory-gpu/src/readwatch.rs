//! Diagnostics: who reads what the card wrote. `VICTORY_READ_WATCH=1`.
//!
//! On the console the CPU and the card share memory: what a shader stores
//! into a texture, or draws into a target, is in title memory for the
//! title's code to read. Here it stays in the texture's host copy, and only
//! the kinds named in `VICTORY_TEXTURE_BACK` are copied back
//! (`crate::texback`). A title that reads another kind reads what lay there
//! before, and nothing says so: its ocean did (boats sank), and what it
//! culls props, plants and shadows by may (they come and go with where the
//! camera points, 2026-11-26).
//!
//! With the switch, the title memory of every texture the card writes
//! (through unordered access, as a target, as depth: where
//! `crate::texback::census` is told) is made inaccessible. The first touch
//! of a page faults; the handler (`crate::watch::install`'s) asks
//! [`fault`], which gives the page its protection back, counts the touch
//! for the texture and logs it at its 1st, 2nd, 4th... with the address of
//! the instruction. A texture is armed again each time the card is seen to
//! write it, up to [`ARMS`] times, so one that is read every frame shows as
//! many touches as arms, and one looked at once when it was made shows one.
//!
//! shortcut: whole 4 KiB pages are taken, so a neighbour that shares a
//! texture's last page counts as a read of it. Reads by the kernel for the
//! title (a file read into such memory) fail in place of faulting; the card
//! writes these textures, files do not.
//! shortcut: a page whose protection another part of the layer changes
//! after the arming (the write guards) is no longer watched.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Times a texture is armed.
const ARMS: u32 = 64;

const PAGE: usize = 4096;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var_os("VICTORY_READ_WATCH").is_some_and(|v| v == "1");
        if on {
            tracing::info!("read watch: title memory of textures the card writes is made inaccessible until touched (VICTORY_READ_WATCH)");
        }
        on
    })
}

struct Watched {
    /// The texture's kind and how the card writes it, for the log.
    kind: (u64, u32, u32),
    how: &'static str,
    end: usize,
    arms: u32,
    /// Pages now inaccessible: each with the protection it had.
    armed: BTreeMap<usize, u32>,
    reads: u64,
    writes: u64,
    /// Arms after which the texture was touched.
    touched_arms: u32,
    touched_since_arm: bool,
}

/// By the first byte of a texture's title memory.
static WATCHED: Mutex<BTreeMap<usize, Watched>> = Mutex::new(BTreeMap::new());

/// Since the start: arms, faults taken.
static COUNTS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The card writes the title texture whose memory is `bytes` at `memory`:
/// its pages are made inaccessible (again).
pub(crate) fn written(memory: usize, bytes: usize, kind: (u64, u32, u32), how: &'static str) {
    if !on() || memory == 0 || bytes == 0 {
        return;
    }
    use windows_sys::Win32::System::Memory::{PAGE_NOACCESS, VirtualProtect};
    let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    let w = watched.entry(memory).or_insert_with(|| Watched {
        kind,
        how,
        end: memory + bytes,
        arms: 0,
        armed: BTreeMap::new(),
        reads: 0,
        writes: 0,
        touched_arms: 0,
        touched_since_arm: false,
    });
    // Armed and untouched since, or armed often enough.
    if w.arms >= ARMS || (w.arms != 0 && !w.touched_since_arm) {
        return;
    }
    w.arms += 1;
    w.touched_since_arm = false;
    COUNTS[0].fetch_add(1, Relaxed);
    let first = memory & !(PAGE - 1);
    let last = (w.end + PAGE - 1) & !(PAGE - 1);
    for page in (first..last).step_by(PAGE) {
        if w.armed.contains_key(&page) {
            continue;
        }
        let mut before = 0;
        // SAFETY: a page of title memory; a page that is not there fails.
        if unsafe { VirtualProtect(page as *const _, PAGE, PAGE_NOACCESS, &mut before) } != 0 {
            w.armed.insert(page, before);
        }
    }
}

/// A fault at `at` (a write if `write`) by the instruction at `rip`:
/// whether it was a page of ours, now accessible again. For the handler.
pub(crate) fn fault(at: usize, rip: usize, write: bool) -> bool {
    if !on() {
        return false;
    }
    let page = at & !(PAGE - 1);
    let said = {
        let Ok(mut watched) = WATCHED.try_lock() else {
            // Another thread is arming: it does not touch title memory
            // under the lock, so this is a second thread's fault; wait.
            let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
            return take(&mut watched, page, at, rip, write).is_some();
        };
        take(&mut watched, page, at, rip, write)
    };
    match said {
        Some(Some((kind, how, memory, reads, writes, touched_arms, arms))) => {
            tracing::info!(
                width = kind.0,
                height = kind.1,
                format = kind.2,
                how,
                memory = format_args!("{memory:#x}"),
                offset = at.saturating_sub(memory),
                write,
                by = %site(rip),
                thread = current_thread(),
                reads,
                writes,
                touched_arms,
                arms,
                "read watch: memory of a texture the card writes was touched"
            );
            true
        }
        Some(None) => true,
        None => false,
    }
}

type Said = (
    (u64, u32, u32),
    &'static str,
    usize,
    u64,
    u64,
    u32,
    u32,
);

/// Gives `page` back if it is armed; what to say of it, if anything.
fn take(watched: &mut BTreeMap<usize, Watched>, page: usize, at: usize, _rip: usize, write: bool) -> Option<Option<Said>> {
    use windows_sys::Win32::System::Memory::VirtualProtect;
    let (&memory, w) = watched.range_mut(..page + PAGE).rev().find(|(_, w)| w.armed.contains_key(&page))?;
    let before = w.armed.remove(&page)?;
    let mut old = 0;
    // SAFETY: the page we made inaccessible gets its protection back.
    unsafe { VirtualProtect(page as *const _, PAGE, before, &mut old) };
    COUNTS[1].fetch_add(1, Relaxed);
    // A touch of a neighbour in the first or last page is not counted.
    if at < memory || at >= w.end {
        return Some(None);
    }
    if write {
        w.writes += 1;
    } else {
        w.reads += 1;
    }
    if !w.touched_since_arm {
        w.touched_since_arm = true;
        w.touched_arms += 1;
    }
    let n = w.reads + w.writes;
    Some(n.is_power_of_two().then_some((w.kind, w.how, memory, w.reads, w.writes, w.touched_arms, w.arms)))
}

fn current_thread() -> u32 {
    // SAFETY: no arguments.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// `rip` as `+offset` into its module where it lies in one, else as it is
/// (the title's code is not a module of the system's).
fn site(rip: usize) -> String {
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    let mut module = std::ptr::null_mut();
    // SAFETY: looks up the module holding the address, no reference.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            rip as *const u16,
            &mut module,
        )
    };
    if found == 0 {
        return format!("{rip:#x}");
    }
    let mut name = [0u16; 260];
    // SAFETY: room for the name.
    let len = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
    let name = String::from_utf16_lossy(&name[..len.min(name.len())]);
    let file = name.rsplit(['\\', '/']).next().unwrap_or_default();
    format!("{file}+{:#x}", rip - module as usize)
}

/// For the log, every few seconds: the textures touched, the most first.
pub(crate) fn log() {
    if !on() {
        return;
    }
    let watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    let mut touched: Vec<_> = watched.iter().filter(|(_, w)| w.reads + w.writes != 0).collect();
    touched.sort_by_key(|(_, w)| std::cmp::Reverse((w.touched_arms, w.reads)));
    let list: Vec<String> = touched
        .iter()
        .take(24)
        .map(|(memory, w)| {
            format!(
                "{}x{} f{} {} at {memory:#x}: touched after {} of {} arms, {} reads {} writes",
                w.kind.0, w.kind.1, w.kind.2, w.how, w.touched_arms, w.arms, w.reads, w.writes
            )
        })
        .collect();
    tracing::info!(
        textures = watched.len(),
        touched = touched.len(),
        arms = COUNTS[0].load(Relaxed),
        faults = COUNTS[1].load(Relaxed),
        "read watch (VICTORY_READ_WATCH): {}",
        list.join("; ")
    );
}
