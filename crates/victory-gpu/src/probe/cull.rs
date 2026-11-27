//! Diagnostics, `VICTORY_CULL_PROBE=1`: the prop culls' chain as the card
//! sees it, through [`crate::probe`].
//!
//! `CS_Prop_BatchCull` (read from its console code, `shouldknow.md`) adds
//! each instance to the instance count of its level's draw entry (a 20-byte
//! argument record in the title's big graphics heap, H[hdr+36] + 20 (k +
//! A[0x68]), dword 1; the count before the add is the instance's slot),
//! stores (alpha, fade, index) at the level's output B_L = H[hdr+12+4L] + 4
//! slot, and then either adds to a 16-byte mesh-dispatch record (route D,
//! H[hdr+88] + 16 (k + A[0x68])) or counts meshlet records into Uav (1,8),
//! Uav (1,24) at k + A[0x68] + A[0x88] and Uav (1,16) (route M). The title's
//! CPU zeroes the counts every frame and reuses that memory within two, so
//! only the card's copy can show what the adds left.
//!
//! Every [`every`] frames (`VICTORY_CULL_PROBE_EVERY`, 30 by default) a frame
//! is probed: at up to 4 of its cull dispatches, for the 24 instances of the
//! main view (view flags P[0x114] without bit 1) nearest the camera, by the
//! title's bytes as `draw.rs` `levels_said` works them out, the records
//! above are copied from the card before the dispatch and after it, and said
//! with the title's bytes at the dispatch: one line an instance. In the same
//! frame up to 8 dispatches of `CS_AllocBatchCSCullOutput` and
//! `CS_BatchCullBatchCSMeshlets` have the first 256 bytes of each buffer view
//! they read or write copied after them, and up to 48 mesh draws by indirect
//! execution whose arguments lie in the cull's heap have their arguments
//! copied after them, as the host copy holds them and as the clamp put them
//! in the list's scratch buffer (`crate::indirect`): what those draws ran.
//!
//! `VICTORY_CULL_PROBE=<part>`: culls whose program name holds `<part>` (say
//! `Tree_BatchCull`) in place of `Prop_BatchCull`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;

use super::{Ask, Got, Source, dwords};
use crate::descriptor::View;
use crate::descriptor::host::{buffer_copy, buffer_extent, buffer_range};
use crate::host::HostList;
use crate::shadow::Shadow;

/// What a program is in the chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Cull,
    Alloc,
    Meshlets,
}

/// The part of the culls' names (`VICTORY_CULL_PROBE`); `None`: off.
fn switch() -> Option<&'static str> {
    static ON: OnceLock<Option<String>> = OnceLock::new();
    ON.get_or_init(|| match std::env::var("VICTORY_CULL_PROBE") {
        Ok(v) if v.trim() == "1" => Some("Prop_BatchCull".to_owned()),
        Ok(v) if !v.trim().is_empty() && v.trim() != "0" => Some(v.trim().to_owned()),
        _ => None,
    })
    .as_deref()
}

/// Whether the probe is on at all.
pub(crate) fn on() -> bool {
    switch().is_some()
}

/// The role of the program named `name` (read once per shader, when it is
/// first seen: `crate::pipeline`).
pub(crate) fn role(name: &str) -> Option<Role> {
    let cull = switch()?;
    if name.contains("AllocBatchCSCullOutput") {
        Some(Role::Alloc)
    } else if name.contains("BatchCullBatchCSMeshlets") {
        Some(Role::Meshlets)
    } else if name.contains(cull) {
        Some(Role::Cull)
    } else {
        None
    }
}

/// Frames between probed frames (`VICTORY_CULL_PROBE_EVERY`).
fn every() -> u64 {
    static EVERY: OnceLock<u64> = OnceLock::new();
    *EVERY.get_or_init(|| std::env::var("VICTORY_CULL_PROBE_EVERY").ok().and_then(|v| v.trim().parse().ok()).filter(|&n| n > 0).unwrap_or(30))
}

/// The most culls, passes and draws probed in a probed frame, and instances
/// at a cull.
const CULLS: u32 = 4;
const PASSES: u32 = 8;
const DRAWS: u32 = 48;
const NEAREST: usize = 24;

/// The draws (their place in the meshlet pass's arguments) of the last
/// probed cull's instances, and what each is.
static WANTED: Mutex<Vec<(u32, String)>> = Mutex::new(Vec::new());

/// Where the meshlet pass puts those draws' arguments (title address),
/// and what each is: a mesh draw that reads them is probed whatever the
/// count of draws probed so far.
static WANTED_ARGS: Mutex<Vec<(u64, String)>> = Mutex::new(Vec::new());

/// The frame [`WANTED`] and [`WANTED_ARGS`] are of: the arguments' addresses
/// are the frame allocator's and mean another draw in a later frame.
static WANTED_FRAME: AtomicU64 = AtomicU64::new(u64::MAX);

/// The frame being probed: its number, what was probed in it, and the
/// cull's heap (title address, bytes).
struct Armed {
    frame: u64,
    culls: u32,
    passes: u32,
    draws: u32,
    heap: (u64, u64),
}

static ARMED: Mutex<Option<Armed>> = Mutex::new(None);

/// Whether a cull dispatch in `frame` is probed: the first of a frame
/// [`every`] frames after the last probed one starts one.
/// shortcut: by the frame the CPU is at when the list is recorded.
fn arm_cull(frame: u64) -> bool {
    let mut armed = ARMED.lock().unwrap_or_else(|e| e.into_inner());
    match &mut *armed {
        Some(a) if a.frame == frame => {
            a.culls += 1;
            a.culls <= CULLS
        }
        Some(a) if frame < a.frame + every() && frame >= a.frame => false,
        _ => {
            *armed = Some(Armed { frame, culls: 1, passes: 0, draws: 0, heap: (0, 0) });
            true
        }
    }
}

/// Whether a pass (`draw` false) or a draw with arguments at `at` is
/// probed now: in the probed frame, while there are fewer than the most,
/// and (a draw) with its arguments in the cull's heap.
fn armed_for(draw: bool, at: u64) -> bool {
    let frame = crate::frame::current();
    let mut armed = ARMED.lock().unwrap_or_else(|e| e.into_inner());
    let Some(a) = armed.as_mut().filter(|a| a.frame == frame) else {
        return false;
    };
    if draw {
        if at < a.heap.0 || at >= a.heap.0 + a.heap.1 || a.draws >= DRAWS {
            return false;
        }
        a.draws += 1;
    } else {
        if a.passes >= PASSES {
            return false;
        }
        a.passes += 1;
    }
    true
}

/// A buffer view a program reads or writes through a table, at (root
/// parameter, dwords into the table).
pub(crate) struct Bound {
    pub(crate) unordered: bool,
    pub(crate) at: (u8, u32),
    pub(crate) view: View,
}

impl Bound {
    fn name(&self) -> String {
        format!("{} {:?}", if self.unordered { "Uav" } else { "Srv" }, self.at)
    }
}

fn find(views: &[Bound], unordered: bool, at: (u8, u32)) -> Option<&Bound> {
    views.iter().find(|b| b.unordered == unordered && b.at == at)
}

/// A range to copy and the host copy it is copied from.
struct Item {
    address: u64,
    len: u32,
    copy: Option<Arc<Shadow>>,
}

/// What a probe asks for and how to say what it found.
pub(crate) struct Probe {
    items: Vec<Item>,
    said: Said,
    /// What the copies before the dispatch found, when they have run.
    before: Arc<Mutex<Option<Vec<Got>>>>,
}

/// How a probe's findings are said.
enum Said {
    Cull(Arc<Cull>),
    /// A pass: its name, frame and the items' labels.
    Pass(String, u64, Vec<String>),
}

/// For the lines of a cull's probe.
struct Cull {
    name: String,
    frame: u64,
    /// The views' host copies, the records' room and what was left out.
    head: String,
    instances: Vec<Instance>,
}

/// An instance probed, as the title's bytes have it, and its items (indices
/// into the probe's items).
struct Instance {
    d: f32,
    level: usize,
    lods: [f32; 4],
    /// The fade fraction to the next level, where it is emitted too.
    fades: Option<f32>,
    hdr: u32,
    i: u32,
    of: u32,
    /// The first draw entry of the level and how many it has, and the draw
    /// index (k + A[0x68]).
    k: u32,
    entries: u32,
    draw: u32,
    /// 'D', 'M', or why nothing is probed.
    route: &'static str,
    w1: Option<usize>,
    b: Option<usize>,
    d_record: Option<usize>,
    m8: Option<usize>,
    m24: Option<(usize, u32)>,
    m16: Option<usize>,
}

/// Items by range, each once.
#[derive(Default)]
struct Items(Vec<Item>);

impl Items {
    fn add(&mut self, address: u64, len: u32, copy: &Option<Arc<Shadow>>) -> usize {
        if let Some(i) = self.0.iter().position(|it| it.address == address && it.len == len) {
            return i;
        }
        self.0.push(Item { address, len, copy: copy.clone() });
        self.0.len() - 1
    }
}

/// The title's dwords at `at`.
fn read(at: u64, n: usize) -> Vec<u32> {
    let mut bytes = vec![0u8; n * 4];
    crate::host::copy_mapped(bytes.as_mut_ptr(), at as *const u8, bytes.len(), false);
    dwords(&bytes)
}

/// Before a cull's dispatch, if its frame is probed: what to probe, worked
/// out from the title's bytes, with the copies before the dispatch
/// recorded into `list`. `slot` gives the title memory (address, bytes) of
/// the buffer in a slot of the title's descriptor heap.
pub(crate) fn before_cull(list: &HostList, name: &str, views: &[Bound], slot: &dyn Fn(u32) -> Option<(u64, u64)>) -> Option<Probe> {
    let frame = crate::frame::current();
    // (Past the most culls of a probed frame the levels' lists are still
    // noted, for the draws' counts; nothing is copied.)
    let notes_only = !arm_cull(frame);
    if notes_only && !ARMED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|a| a.frame == frame) {
        return None;
    }
    let heap_view = find(views, false, (0, 688))?;
    let (heap, heap_len) = buffer_extent(&heap_view.view)?;
    let (headers, headers_len) = buffer_extent(&find(views, false, (1, 0))?.view)?;
    if let Some(a) = ARMED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        a.heap = (heap, heap_len);
    }
    // The copy the cull adds and stores to the heap through: its Uav
    // (0,1480) (the Srv (0,688) reads the same bytes).
    let heap_copy = find(views, true, (0, 1480)).or(Some(heap_view)).and_then(|b| buffer_copy(&b.view)).map(|c| c.0);
    let small = |at: (u8, u32)| find(views, true, at).and_then(|b| buffer_copy(&b.view));
    let (m8, m16, m24) = (small((1, 8)), small((1, 16)), small((1, 24)));
    let room = find(views, true, (1, 16)).and_then(|b| buffer_range(&b.view)).map(|r| r.1 / 16);
    let head = head(views, heap_copy.as_ref(), room);
    // Every instance of the main view: (distance, header, instance, level).
    let list_of = read(headers, (headers_len / 4).min(4096) as usize);
    let mut distinct = list_of.clone();
    distinct.sort_unstable();
    distinct.dedup();
    let mut found: Vec<(f32, u32, u32, usize)> = Vec::new();
    let mut seen = 0u64;
    for &hdr in &distinct {
        let h = read(heap + u64::from(hdr), 26);
        let (p, a, count) = (h[0], h[2], h[16]);
        if count == 0 || count > 1 << 16 {
            continue;
        }
        let (base, first) = if h[10] != 0 {
            match slot(h[10]) {
                Some((address, _)) => (address, 0),
                None => continue,
            }
        } else if h[11] == u32::MAX {
            continue;
        } else {
            (heap, u64::from(h[11]))
        };
        let camera = read(heap + u64::from(p) + 0x108, 4);
        if camera[3] & 2 != 0 {
            continue;
        }
        let arch = read(heap + u64::from(a), 0x90 / 4);
        let lods: [f32; 4] = std::array::from_fn(|k| f32::from_bits(arch[0x48 / 4 + k]));
        let records = read(base + first, count as usize * 16);
        // By level: the instances that want it, the nearest of them, and
        // those of the level before that fade into it.
        let last = (1..4).rev().find(|&k| lods[k] >= 0.0).unwrap_or(0);
        let mut wants = [(0u32, f32::INFINITY, 0u32); 4];
        for i in 0..count as usize {
            let r = &records[i * 16..i * 16 + 16];
            let d = (0..3).map(|axis| f32::from_bits(camera[axis]) - f32::from_bits(r[axis * 4 + 3])).map(|x| x * x).sum::<f32>().sqrt();
            if d.is_finite() {
                seen += 1;
                let level = crate::draw::level_of(&lods, d).min(3);
                found.push((d, hdr, i as u32, level));
                wants[level].0 += 1;
                wants[level].1 = wants[level].1.min(d);
                let f = (lods[level] - d) / f32::from_bits(arch[0x30 / 4 + level.min(2)]);
                if level < last && (0.0..1.0).contains(&f) {
                    wants[level + 1].2 += 1;
                }
            }
        }
        for (level, &(own, nearest, fading)) in wants.iter().enumerate() {
            if h[3 + level] != u32::MAX && (own > 0 || fading > 0) {
                let what =
                    format!("level {level} of {lods:?}, header {hdr:#x}: {own} of {count} instances want it, the nearest at {nearest:.1} m, {fading} fade into it");
                note_list(frame, heap + u64::from(h[3 + level]), level, what);
            }
        }
    }
    if notes_only {
        return None;
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The nearest of each level, eight of each: the nearest of all are
    // nearly all of level 0, and it is a middle level that is not drawn.
    let mut taken = [0usize; 4];
    found.retain(|f| {
        let n = &mut taken[f.3.min(3)];
        *n += 1;
        *n <= NEAREST / 3
    });
    let mut items = Items::default();
    let mut instances = Vec::new();
    for &(d, hdr, i, level) in &found {
        let h = read(heap + u64::from(hdr), 26);
        let arch = read(heap + u64::from(h[2]), 0x90 / 4);
        let w = |at: usize| arch[at / 4];
        let lods: [f32; 4] = std::array::from_fn(|k| f32::from_bits(w(0x48 + 4 * k)));
        let ends = [w(0x6c), w(0x70), w(0x74), w(0x78)];
        let (from, to) = (if level == 0 { 0 } else { ends[level - 1] }, ends[level.min(3)]);
        let fade = if level < 3 { (lods[level] - d) / f32::from_bits(w(0x30 + 4 * level)) } else { f32::INFINITY };
        let draw = w(0x68).wrapping_add(from);
        let mut it = Instance {
            d,
            level,
            lods,
            fades: (fade < 1.0 && level < 3).then_some(fade),
            hdr,
            i,
            of: h[16],
            k: from,
            entries: to.saturating_sub(from),
            draw,
            route: "-",
            w1: None,
            b: None,
            d_record: None,
            m8: None,
            m24: None,
            m16: None,
        };
        let output = h[3 + level];
        if to <= from || from > 1 << 20 {
            it.route = "no entries";
        } else if output == u32::MAX {
            it.route = "no output";
        } else {
            let at = |offset: u32| heap + u64::from(offset);
            if h[9] != u32::MAX {
                it.w1 = Some(items.add(at(h[9]) + 20 * u64::from(draw), 20, &heap_copy));
            }
            it.b = Some(items.add(at(output), 64, &heap_copy));
            let e = read(at(h[19]) + 12 * u64::from(draw), 3);
            if e[0] == 0 {
                it.route = "D";
                it.d_record = Some(items.add(at(h[22]) + 16 * u64::from(draw), 16, &heap_copy));
            } else {
                it.route = "M";
                if let Some((copy, address, len)) = &m8 {
                    it.m8 = Some(items.add(*address, (*len).min(32) as u32, &Some(copy.clone())));
                }
                // shortcut: the counts' view is taken for one of 4-byte
                // elements (R32, as the listing reads it).
                let element = draw.wrapping_add(w(0x88));
                if let Some((copy, address, len)) = &m24
                    && u64::from(element) * 4 + 4 <= *len
                {
                    it.m24 = Some((items.add(address + 4 * u64::from(element), 4, &Some(copy.clone())), element));
                }
                if let Some((copy, address, len)) = &m16
                    && *len >= 64
                {
                    it.m16 = Some(items.add(*address, 64, &Some(copy.clone())));
                }
            }
        }
        instances.push(it);
    }
    // The draws of the probed instances that go by the meshlet route:
    // their arguments are looked at after the meshlet pass (`before_pass`).
    {
        let mut wanted = WANTED.lock().unwrap_or_else(|e| e.into_inner());
        // (Of every probed cull of the frame: one of a shadow view, which
        // has no instance of the main view, used to empty the list.)
        if WANTED_FRAME.swap(frame, Ordering::Relaxed) != frame {
            wanted.clear();
            WANTED_ARGS.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        for it in instances.iter().filter(|it| it.route == "M") {
            if let Some((_, element)) = it.m24 {
                if !wanted.iter().any(|w: &(u32, String)| w.0 == element) {
                    wanted.push((element, format!("level {} at {:.1} m, header {:#x}", it.level, it.d, it.hdr)));
                }
            }
        }
    }
    let head = format!("{head}; the {} nearest of {seen} instances of the main view", instances.len());
    let probe = Probe {
        items: items.0,
        said: Said::Cull(Arc::new(Cull { name: name.to_owned(), frame, head, instances })),
        before: Arc::default(),
    };
    let into = probe.before.clone();
    super::take(list, asks(&probe.items), move |got| *into.lock().unwrap_or_else(|e| e.into_inner()) = Some(got));
    Some(probe)
}

/// The cull's views and the host copies they resolve to, beside the heap's
/// (`descriptor/host.rs` `buffer_copy`, which the views' slots are made
/// on): a view on another copy than the heap's reads and writes other
/// bytes than the heap's views do.
fn head(views: &[Bound], heap: Option<&Arc<Shadow>>, room: Option<u64>) -> String {
    let mut said = Vec::new();
    for b in views {
        let Some((copy, address, len)) = buffer_copy(&b.view) else {
            said.push(format!("{} no host copy", b.name()));
            continue;
        };
        let whose = match heap {
            Some(h) if h.id() == copy.id() => " (the heap's)",
            Some(h) if h.offset_in(address).is_some() => " (NOT the heap's, though in its range)",
            _ => "",
        };
        said.push(format!("{} {address:#x}+{len:#x} in {}{whose}", b.name(), super::said(&copy, address, len)));
    }
    let (left, bytes) = super::left_out();
    format!(
        "the views' host copies: {}; records' room in Uav (1, 16): {}; left out so far {left} asks, {bytes} bytes",
        said.join(", "),
        room.map_or("?".to_owned(), |r| r.to_string())
    )
}

/// The asks of `items`, each from its host copy.
fn asks(items: &[Item]) -> Vec<Ask> {
    items
        .iter()
        .map(|it| Ask {
            label: String::new(),
            address: it.address,
            len: it.len,
            from: it.copy.as_ref().and_then(|c| Source::of(c, it.address, u64::from(it.len))),
        })
        .collect()
}

/// Before a pass of the chain, if its frame is probed: what to probe after
/// it (nothing is copied before).
pub(crate) fn before_pass(name: &str, views: &[Bound]) -> Option<Probe> {
    if !armed_for(false, 0) {
        return None;
    }
    let mut items = Vec::new();
    let mut labels = Vec::new();
    for b in views {
        let Some((copy, address, len)) = buffer_copy(&b.view) else {
            continue;
        };
        // (Of the meshlet pass's list, Uav (0, 32), its first 48 KiB: the
        // entries (meshlet, slot) the mesh draws of the frame read.)
        let n = len.min(if b.unordered && b.at == (0, 32) && name.contains("BatchCullBatchCSMeshlets") { 48 << 10 } else { 256 }) as u32;
        labels.push(format!("{} {address:#x}+{len:#x} in {}", b.name(), super::said(&copy, address, u64::from(n))));
        items.push(Item { address, len: n, copy: Some(copy.clone()) });
        // The meshlet pass's arguments of the probed instances' draws
        // (16 bytes each at the draw's place in its Uav (0, 40)).
        if b.unordered && b.at == (0, 40) {
            for (element, what) in WANTED.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                let at = address + 16 * u64::from(*element);
                let known = WANTED_ARGS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|w| w.0 == at);
                if u64::from(*element) * 16 + 16 <= len && !known {
                    labels.push(format!("draw {element} ({what}) arguments at {at:#x}"));
                    WANTED_ARGS.lock().unwrap_or_else(|e| e.into_inner()).push((at, what.clone()));
                    items.push(Item { address: at, len: 16, copy: Some(copy.clone()) });
                }
            }
        }
    }
    Some(Probe { items, said: Said::Pass(name.to_owned(), crate::frame::current(), labels), before: Arc::default() })
}

/// After the dispatch: the copies after it, said with what was found
/// before it once the list has run.
pub(crate) fn after(list: &HostList, probe: Probe) {
    let Probe { items, said, before } = probe;
    super::take(list, asks(&items), move |got| match said {
        Said::Cull(cull) => {
            let before = before.lock().unwrap_or_else(|e| e.into_inner()).take();
            say_cull(&cull, before.as_deref(), &got);
        }
        Said::Pass(name, frame, labels) => {
            let views: Vec<String> = labels
                .iter()
                .zip(&got)
                .map(|(label, g)| format!("{label}: title {:x?}, card after {}", dwords(&g.title), card(&g.card, |b| format!("{:x?}", dwords(b)))))
                .collect();
            tracing::info!(frame, "cull probe {name}: {}", views.join(" | "));
        }
    });
}

/// What the card's copy held, or why there is nothing.
fn card(card: &Result<Vec<u8>, &'static str>, show: impl Fn(&[u8]) -> String) -> String {
    match card {
        Ok(bytes) => show(bytes),
        Err(why) => (*why).to_owned(),
    }
}

/// An item's three versions: the card's before the dispatch, the title's at
/// it, the card's after it.
fn three(before: Option<&[Got]>, after: &[Got], at: usize, show: &dyn Fn(&[u8]) -> String) -> String {
    let was = before.and_then(|b| b.get(at)).map_or("-".to_owned(), |g| card(&g.card, show));
    let Some(g) = after.get(at) else {
        return "-".to_owned();
    };
    format!("card before {was}, title {}, card after {}", show(&g.title), card(&g.card, show))
}

fn say_cull(cull: &Cull, before: Option<&[Got]>, after: &[Got]) {
    let frame = cull.frame;
    tracing::info!(frame, "cull probe {}: {}", cull.name, cull.head);
    let n = cull.instances.len();
    for (j, it) in cull.instances.iter().enumerate() {
        let mut line = format!(
            "{:.1} m, level {} of {:?}{}, header {:#x} instance {} of {}, entry {} of {} (draw {}), route {}",
            it.d,
            it.level,
            it.lods,
            it.fades.map_or(String::new(), |f| format!(" (fades into {} at {f:.2})", it.level + 1)),
            it.hdr,
            it.i,
            it.of,
            it.k,
            it.entries,
            it.draw,
            it.route
        );
        let count = |b: &[u8]| dwords(b).get(1).map_or("?".to_owned(), u32::to_string);
        let mut slots = 0usize;
        if let Some(at) = it.w1 {
            line += &format!(" | instance count: {}", three(before, after, at, &count));
            let record = |b: &[u8]| format!("{:x?}", dwords(b));
            line += &format!(" (record after {})", after.get(at).map_or("-".to_owned(), |g| card(&g.card, record)));
            slots = after.get(at).and_then(|g| g.card.as_ref().ok()).and_then(|b| dwords(b).get(1).copied()).unwrap_or(0) as usize;
        }
        if let Some(at) = it.b {
            // (alpha, fade, instance) of the slots the count says are used.
            let words = |b: &[u8]| {
                let w: Vec<String> = dwords(b).iter().take(slots.min(16)).map(|w| format!("({},{},{})", w >> 24, (w >> 16) & 0xff, w & 0xffff)).collect();
                format!("[{}]", w.join(" "))
            };
            let address = after.get(at).map_or(0, |g| g.address);
            line += &format!(" | B_L {address:#x} slots 0..{}: {}", slots.min(16), three(before, after, at, &words));
        }
        let all = |b: &[u8]| format!("{:x?}", dwords(b));
        if let Some(at) = it.d_record {
            line += &format!(" | route D record: {}", three(before, after, at, &all));
        }
        if let Some(at) = it.m8 {
            let first = |b: &[u8]| dwords(b).first().map_or("?".to_owned(), u32::to_string);
            line += &format!(" | (1,8)[0] meshlet records: {}", three(before, after, at, &first));
        }
        if let Some((at, element)) = it.m24 {
            let first = |b: &[u8]| dwords(b).first().map_or("?".to_owned(), u32::to_string);
            line += &format!(" | (1,24)[{element}]: {}", three(before, after, at, &first));
        }
        if let Some(at) = it.m16 {
            line += &format!(" | (1,16)[0..4] after: {}", after.get(at).map_or("-".to_owned(), |g| card(&g.card, all)));
        }
        tracing::info!(frame, "cull probe {} {}/{n}: {line}", cull.name, j + 1);
    }
}

/// Whether a mesh draw by indirect execution with its arguments at title
/// `arguments` is probed ([`draw`]): in a probed frame, with them in the
/// cull's heap, while fewer than the most were.
/// What probed instance's draw reads its arguments at title `arguments`,
/// if one does.
pub(crate) fn wanted_draw(arguments: u64) -> Option<String> {
    if WANTED_FRAME.load(Ordering::Relaxed) != crate::frame::current() {
        return None;
    }
    WANTED_ARGS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|w| w.0 == arguments).map(|w| w.1.clone())
}

pub(crate) fn draw_wanted(arguments: u64) -> bool {
    if let Some(what) = wanted_draw(arguments) {
        tracing::info!("cull probe: the mesh draw of a probed instance's draw ({what}) reads its arguments at {arguments:#x}");
        return true;
    }
    armed_for(true, arguments)
}

/// After a mesh draw by indirect execution that is probed ([`draw_wanted`]),
/// with its arguments (`stride` bytes apart, `max` records) at title
/// `arguments` of host copy `args`, its count at `counter` if it has one,
/// and the records clamped for it at `scratch` (a buffer of the list's,
/// offset, the state it is in): copies of the first 16 records from both
/// places, and of the count.
pub(crate) fn draw(
    list: &HostList,
    pipeline: &str,
    args: &Arc<Shadow>,
    arguments: u64,
    (stride, max): (u32, u32),
    counter: Option<(&Arc<Shadow>, u64)>,
    scratch: Option<(&ID3D12Resource, u64, D3D12_RESOURCE_STATES)>,
) {
    let len = stride.saturating_mul(max.min(16));
    let mut asks = vec![Ask { label: "source".into(), address: arguments, len, from: Source::of(args, arguments, u64::from(len)) }];
    if let Some((copy, at)) = counter {
        asks.push(Ask { label: format!("count at {at:#x}"), address: at, len: 4, from: Source::of(copy, at, 4) });
    }
    if let Some((buffer, at, state)) = scratch {
        let from = Source { buffer: buffer.clone(), offset: at, state: Some(state), said: "the list's clamped scratch".into() };
        asks.push(Ask { label: "clamped".into(), address: 0, len, from: Some(from) });
    }
    let (frame, pipeline) = (crate::frame::current(), pipeline.to_owned());
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    let n = DRAWN.fetch_add(1, Ordering::Relaxed) + 1;
    super::take(list, asks, move |got| {
        let records = |b: &[u8]| {
            let w = dwords(b);
            let per = (stride as usize / 4).max(1);
            let r: Vec<String> = w.chunks(per).map(|r| format!("{r:x?}")).collect();
            r.join(" ")
        };
        let said: Vec<String> = got
            .iter()
            .map(|g| {
                let title = if g.address == 0 { String::new() } else { format!("title {}, ", records(&g.title)) };
                format!("{} ({}): {title}card {}", g.label, g.said, card(&g.card, records))
            })
            .collect();
        tracing::info!(frame, n, "cull probe: mesh draw {pipeline} arguments at {arguments:#x}, stride {stride}, max {max}: {}", said.join(" | "));
    });
}

/// At a mesh draw of a probed instance (`what`): the card's bytes of the
/// small buffer views the draw's mesh program reads (`views`: a name, the
/// host copy, the title address and the bytes), beside the title's. The
/// instance words the cull stored (the mesh program's fade and instance
/// index come from them) are among these: are they, at the draw, what the
/// cull left?
pub(crate) fn draw_small(list: &HostList, what: &str, views: Vec<(String, Arc<Shadow>, u64, u64)>) {
    let asks: Vec<Ask> = views
        .into_iter()
        .map(|(label, copy, address, len)| {
            let len = len.min(160);
            Ask { label, address, len: len as u32, from: Source::of(&copy, address, len) }
        })
        .collect();
    if asks.is_empty() {
        return;
    }
    let what = what.to_owned();
    let frame = crate::frame::current();
    super::take(list, asks, move |got| {
        let said: Vec<String> = got
            .iter()
            .map(|g| format!("{} at {:#x}: title {:x?}, card {}", g.label, g.address, dwords(&g.title), card(&g.card, |b| format!("{:x?}", dwords(b)))))
            .collect();
        tracing::info!(frame, "cull probe: at the mesh draw of a probed instance ({what}), its small views on the card: {}", said.join(" | "));
    });
}

/// The levels' instance lists of the probed frame: the frame, and by the
/// title address of a level's list (B_L) its level and what it is. A mesh
/// draw whose mesh program reads a view at such an address draws that level
/// of that header ([`count_begin`]).
static LISTS: Mutex<(u64, Option<HashMap<u64, (usize, String)>>)> = Mutex::new((u64::MAX, None));

/// Notes the list of level `level` at title `address` in `frame`.
fn note_list(frame: u64, address: u64, level: usize, what: String) {
    let mut lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
    if lists.0 != frame {
        *lists = (frame, None);
    }
    lists.1.get_or_insert_with(Default::default).insert(address, (level, what));
}

/// Whether mesh draws recorded now may be counted ([`count_begin`]): in a
/// probed frame, after one of its culls.
pub(crate) fn counting() -> bool {
    on() && LISTS.lock().unwrap_or_else(|e| e.into_inner()).0 == crate::frame::current()
}

/// The most draws counted in a probed frame, and of one level.
const COUNTED: u32 = 384;
const COUNTED_LEVEL: u32 = 96;
/// Bytes of a counted draw in the read-back buffer: the samples passed (8),
/// then the pipeline statistics (88, or 112 with the mesh program's).
const COUNT_BYTES: u64 = 128;

/// The queries of a probed frame's counted draws.
struct Pool {
    frame: u64,
    occlusion: ID3D12QueryHeap,
    stats: ID3D12QueryHeap,
    /// Whether the statistics have the mesh program's (the host says so).
    wide: bool,
    back: ID3D12Resource,
    next: u32,
    levels: [u32; 4],
}

static POOL: Mutex<Option<Pool>> = Mutex::new(None);

/// A draw being counted: between [`count_begin`] and [`count_end`].
pub(crate) struct Counting {
    occlusion: ID3D12QueryHeap,
    stats: ID3D12QueryHeap,
    wide: bool,
    back: ID3D12Resource,
    slot: u32,
    what: String,
}

fn stats_type(wide: bool) -> D3D12_QUERY_TYPE {
    if wide { D3D12_QUERY_TYPE_PIPELINE_STATISTICS1 } else { D3D12_QUERY_TYPE_PIPELINE_STATISTICS }
}

/// Before a mesh draw in a probed frame whose mesh program reads buffer
/// views at the title addresses `views`: if one of them is a level's
/// instance list of this frame's cull, queries are begun around the draw
/// (samples passed; pipeline statistics), to be ended by [`count_end`].
/// Gives the queries and which of `views` it was.
pub(crate) fn count_begin(list: &HostList, views: &[u64]) -> Option<(Counting, usize)> {
    let frame = crate::frame::current();
    let (which, level, what) = {
        let lists = LISTS.lock().unwrap_or_else(|e| e.into_inner());
        if lists.0 != frame {
            return None;
        }
        let known = lists.1.as_ref()?;
        let (which, found) = views.iter().enumerate().find_map(|(i, a)| known.get(a).map(|f| (i, f)))?;
        (which, found.0.min(3), found.1.clone())
    };
    let host = crate::host::host()?;
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    if pool.as_ref().is_none_or(|p| p.frame != frame) {
        static WIDE: OnceLock<bool> = OnceLock::new();
        let wide = *WIDE.get_or_init(|| {
            let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS9::default();
            // SAFETY: a feature structure of its size.
            let known = unsafe {
                host.device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS9, (&raw mut o).cast(), size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS9>() as u32)
            };
            known.is_ok() && o.MeshShaderPipelineStatsSupported.as_bool()
        });
        let heap = |kind: D3D12_QUERY_HEAP_TYPE| {
            let mut heap: Option<ID3D12QueryHeap> = None;
            // SAFETY: plain object creation.
            unsafe { host.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: kind, Count: COUNTED, NodeMask: 0 }, &mut heap).ok()? };
            heap
        };
        let occlusion = heap(D3D12_QUERY_HEAP_TYPE_OCCLUSION)?;
        let stats = heap(if wide { D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS1 } else { D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS })?;
        let back = host.read_back_buffer(u64::from(COUNTED) * COUNT_BYTES)?;
        crate::host::name(&back, || "probe of counted draws".to_owned());
        *pool = Some(Pool { frame, occlusion, stats, wide, back, next: 0, levels: [0; 4] });
    }
    let p = pool.as_mut()?;
    if p.next >= COUNTED || p.levels[level] >= COUNTED_LEVEL {
        return None;
    }
    let slot = p.next;
    p.next += 1;
    p.levels[level] += 1;
    let c = Counting { occlusion: p.occlusion.clone(), stats: p.stats.clone(), wide: p.wide, back: p.back.clone(), slot, what };
    drop(pool);
    list.keep(&c.occlusion);
    list.keep(&c.stats);
    list.keep(&c.back);
    // SAFETY: an open list; our heaps, a slot of them no other draw has.
    unsafe {
        list.list.BeginQuery(&c.occlusion, D3D12_QUERY_TYPE_OCCLUSION, slot);
        list.list.BeginQuery(&c.stats, stats_type(c.wide), slot);
    }
    Some((c, which))
}

/// After the draw [`count_begin`] began queries for: they are ended and
/// resolved, and said once the list has run with `said` (the programs and
/// the like) and the card's first words of the level's list (`words`: its
/// host copy, title address and bytes).
pub(crate) fn count_end(list: &HostList, c: Counting, said: String, words: Option<(Arc<Shadow>, u64, u64)>, matrices: Option<(u64, u64)>, more: Vec<(String, Arc<Shadow>, u64, u64)>) {
    // The instances' matrices as the title has them now (64 bytes each, the
    // place in the last column of the first three rows): where the listed
    // instances stand.
    let matrices = matrices.map(|(address, len)| read(address, (len.min(16 << 10) / 4) as usize)).unwrap_or_default();
    let at = u64::from(c.slot) * COUNT_BYTES;
    // SAFETY: an open list; the queries begun in it, our read-back buffer
    // (always a copy's destination), the slot's bytes inside it.
    unsafe {
        list.list.EndQuery(&c.stats, stats_type(c.wide), c.slot);
        list.list.EndQuery(&c.occlusion, D3D12_QUERY_TYPE_OCCLUSION, c.slot);
        list.list.ResolveQueryData(&c.occlusion, D3D12_QUERY_TYPE_OCCLUSION, c.slot, 1, &c.back, at);
        list.list.ResolveQueryData(&c.stats, stats_type(c.wide), c.slot, 1, &c.back, at + 8);
    }
    let listed = usize::from(words.is_some());
    let mut asks: Vec<Ask> = words
        .map(|(copy, address, len)| {
            let len = len.min(96);
            Ask { label: String::new(), address, len: len as u32, from: Source::of(&copy, address, len) }
        })
        .into_iter()
        .collect();
    asks.extend(more.into_iter().map(|(label, copy, address, len)| Ask { label, address, len: len as u32, from: Source::of(&copy, address, len) }));
    let frame = crate::frame::current();
    super::take(list, asks, move |got| {
        let mut n = [0u64; 15];
        let mut data = std::ptr::null_mut();
        // SAFETY: our read-back buffer, the slot's 128 bytes inside it,
        // resolved by the list that has run.
        let read = unsafe {
            if c.back.Map(0, None, Some(&mut data)).is_ok() && !data.is_null() {
                std::ptr::copy_nonoverlapping(data.cast::<u8>().cast_const().add(at as usize), n.as_mut_ptr().cast::<u8>(), 120);
                c.back.Unmap(0, None);
                true
            } else {
                false
            }
        };
        if !read {
            tracing::info!(frame, "cull probe: counted draw ({}; {said}): read-back buffer not mapped", c.what);
            return;
        }
        // (After the samples: IA vertices, IA primitives, VS, GS, GS
        // primitives, C invocations, C primitives, PS, HS, DS, CS; then
        // AS, MS invocations, MS primitives.)
        let mesh = if c.wide { format!("mesh program invocations {}, its primitives {}, ", n[13], n[14]) } else { String::new() };
        let words = got.first().map_or(String::new(), |g| {
            let show = |b: &[u8]| {
                let w: Vec<String> = dwords(b).iter().map(|w| format!("({},{},{})", w >> 24, (w >> 16) & 0xff, w & 0xffff)).collect();
                w.join(" ")
            };
            format!("; the list's first words on the card at {:#x} (alpha, fade, instance): [{}]", g.address, card(&g.card, show))
        });
        let places = got.first().and_then(|g| g.card.as_ref().ok()).map_or(String::new(), |b| {
            let at: Vec<String> = dwords(b)
                .iter()
                .filter(|&&w| w >> 16 != 0)
                .take(8)
                .filter_map(|w| {
                    let i = (w & 0xffff) as usize;
                    let m = matrices.get(i * 16..i * 16 + 12)?;
                    Some(format!("{i}:({:.1},{:.1},{:.1})", f32::from_bits(m[3]), f32::from_bits(m[7]), f32::from_bits(m[11])))
                })
                .collect();
            format!("; places of its instances: {}", at.join(" "))
        });
        let more: String = got
            .iter()
            .skip(listed)
            .map(|g| match g.label.strip_prefix("compared ") {
                // (A long range: only whether the card has the title's bytes.)
                Some(what) => {
                    let title = dwords(&g.title);
                    let said = card(&g.card, |b| {
                        let on_card = dwords(b);
                        let differ: Vec<usize> = (0..title.len().min(on_card.len())).filter(|&i| title[i] != on_card[i]).collect();
                        let zeros = |w: &[u32]| w.iter().filter(|&&x| x == 0).count();
                        match differ.first() {
                            None => format!("the SAME as the title's ({} dwords, {} of them 0)", title.len(), zeros(&title)),
                            Some(&i) => format!(
                                "DIFFERS from the title's in {} of {} dwords (0 on the card {}, in the title {}), first at dword {i}: title {:x?}, card {:x?}",
                                differ.len(),
                                title.len(),
                                zeros(&on_card),
                                zeros(&title),
                                &title[i..(i + 6).min(title.len())],
                                &on_card[i..(i + 6).min(on_card.len())]
                            ),
                        }
                    });
                    format!("; {what} at {:#x} in {}: on the card {said}", g.address, g.said)
                }
                None => format!("; {} at {:#x}: title {:x?}, card {}", g.label, g.address, dwords(&g.title), card(&g.card, |b| format!("{:x?}", dwords(b)))),
            })
            .collect();
        tracing::info!(
            frame,
            "cull probe: counted draw ({}; {said}): {mesh}primitives to the rasteriser {}, drawn after clipping {}, pixel program invocations {}, samples passed {}{words}{places}{more}",
            c.what,
            n[6],
            n[7],
            n[8],
            n[0]
        );
    });
}

/// Once a probed frame for each place: the view constants a counted draw's
/// mesh program reads (the title's floats), to work out where its instances
/// come to on the screen.
pub(crate) fn view_constants(address: u64, len: u64) {
    static SAID: Mutex<(u64, Vec<u64>)> = Mutex::new((u64::MAX, Vec::new()));
    let frame = crate::frame::current();
    {
        let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
        if said.0 != frame {
            *said = (frame, Vec::new());
        }
        if said.1.contains(&address) {
            return;
        }
        said.1.push(address);
    }
    let floats: Vec<f32> = read(address, (len.min(0x200) / 4) as usize).iter().map(|w| f32::from_bits(*w)).collect();
    tracing::info!(frame, "cull probe: view constants at {address:#x}+{len:#x}: {floats:?}");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Queries begun and ended round a place in a list resolve into the
    /// read-back buffer and are said once the list has run; the debug layer,
    /// when on, finds nothing wrong. Only a view at a noted list is counted.
    #[test]
    fn a_draw_of_a_noted_list_is_counted() {
        let Some(host) = crate::host::host() else {
            return;
        };
        let _ = host.log_messages();
        let Ok(list) = host.new_list() else {
            return;
        };
        note_list(crate::frame::current(), 0x1234_0000, 1, "test".to_owned());
        assert!(count_begin(&list, &[0x10, 0x20]).is_none());
        let Some((counting, which)) = count_begin(&list, &[0x10, 0x1234_0000]) else {
            return;
        };
        assert_eq!(which, 1);
        assert_eq!(counting.slot, 0);
        count_end(&list, counting, "test".to_owned(), None, None, Vec::new());
        list.close();
        assert_eq!(host.log_messages(), None, "the debug layer found an error");
        host.execute(&[&list]);
        list.reset();
    }
}
