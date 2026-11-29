//! Views the title places over textures shaders write, in another format,
//! read where those textures are (`VICTORY_ALIAS_CAST=1`; off by default).
//!
//! The title packs light as R9G9B9E5 into R32_UINT textures with compute
//! shaders and samples them through R9G9B9E5 views placed at the textures'
//! addresses ([`super::alias_of`]). Without this, each such view gets a
//! texture of its own on the host and a buffer as big as the texture, and
//! the texels are copied through the buffer whenever the source changed in
//! a list (`crate::texture::alias`): one run made 59 of them, 11 at
//! 2560x1440, some hundreds of megabytes of the card's memory, which on
//! this PC counts as commit too. With the switch, host copies of textures
//! shaders write through unordered access are made castable to the other
//! formats of their texel width (relaxed format casting), and such a view
//! is made of the written texture itself in the view's format: the card
//! reads the very bits the console's view reads, with no copy and neither
//! of the two textures.
//!
//! What stays as before: a host that cannot cast (no relaxed format
//! casting, or a texture it would not make castable: said once), formats
//! that cannot be cast (another width, typeless, compressed), and slots made
//! of the placed texture's own copy before the written texture was known
//! there (those go on being copied into, as they show that copy).

#[cfg(windows)]
use super::{BUFFER, HostTexture, ResourceDesc, alias_of, fills, host_copy, made_copy, pc_format, resource};
use super::family;
#[cfg(windows)]
use crate::object::This;
#[cfg(windows)]
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The formats a host texture in `format` may be made castable to: the
/// uncompressed colour formats of its texel width. The host lets a texture
/// made with such a list be viewed in any format of it (relaxed format
/// casting: formats of one unit size, not planar, not compressed), so a
/// view the title placed over it in another format reads its texels where
/// they are. R9G9B9E5 is among the 32-bit ones: it is an uncompressed
/// format of 4 bytes a texel. Typeless formats key the set of their width
/// and are in none; depth, video, console-only and optional 16-bit formats
/// (B5G6R5, B5G5R5A1, B4G4R4A4) are in none and key none. Empty for any
/// other format.
pub(crate) fn castable_formats(format: u32) -> &'static [u32] {
    const W128: &[u32] = &[2, 3, 4];
    const W64: &[u32] = &[10, 11, 12, 13, 14, 16, 17, 18];
    const W32: &[u32] = &[24, 25, 26, 28, 29, 30, 31, 32, 34, 35, 36, 37, 38, 41, 42, 43, 67, 87, 88, 91, 93];
    const W16: &[u32] = &[49, 50, 51, 52, 54, 56, 57, 58, 59];
    const W8: &[u32] = &[61, 62, 63, 64, 65];
    // (Typeless formats, by width.)
    const T128: &[u32] = &[1];
    const T64: &[u32] = &[9, 15];
    const T32: &[u32] = &[23, 27, 33, 39, 90, 92];
    const T16: &[u32] = &[48, 53];
    const T8: &[u32] = &[60];
    [(W128, T128), (W64, T64), (W32, T32), (W16, T16), (W8, T8)]
        .into_iter()
        .find(|(set, typeless)| set.contains(&format) || typeless.contains(&format))
        .map_or(&[], |(set, _)| set)
}

/// How a view in format `view` of a texture the host made in format `own`,
/// castable to the formats `cast`, is made: of that texture as it is (the
/// same format, or one of the family of a typeless `own`), cast, or not at
/// all (the texels are copied into a texture of the view's own:
/// `crate::texture::alias`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AliasRead {
    Same,
    Cast,
    Copy,
}

pub(crate) fn alias_read(own: u32, cast: &[u32], view: u32) -> AliasRead {
    // (Every family has more than one format, its typeless one first.)
    let typeless = |f: u32| family(f) == f && family(f + 1) == f;
    if view == 0 || typeless(view) {
        AliasRead::Copy
    } else if view == own || (typeless(own) && family(view) == own) {
        AliasRead::Same
    } else if cast.contains(&view) {
        AliasRead::Cast
    } else {
        AliasRead::Copy
    }
}

/// What a read of a placed view over a texture shaders write does: read
/// that texture in place (`cast`: the host can view it in the view's
/// format), and copy into the placed texture's own copy as before when a
/// slot shows that copy (`plain`: a slot was made of it, before the written
/// texture was known there or while it could not be cast).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Read {
    /// In place only: no copy, and neither the buffer nor the placed copy.
    InPlace,
    /// In place for the slots made so, and copied for those made before.
    Both,
    /// Copied, as before.
    Copy,
}

pub(crate) fn read_kind(cast: bool, plain: bool) -> Read {
    match (cast, plain) {
        (false, _) => Read::Copy,
        (true, false) => Read::InPlace,
        (true, true) => Read::Both,
    }
}

#[cfg(all(test, windows))]
thread_local! {
    /// The switch as a test on this thread sets it (the variable is read
    /// once for the whole process, and other tests make textures too).
    static FORCED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the host can make textures castable: relaxed format casting
/// (D3D12 options 12) and the device that makes such textures.
#[cfg(windows)]
pub(crate) fn relaxed() -> bool {
    static RELAXED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let Some(host) = crate::host::host() else { return false };
    *RELAXED.get_or_init(|| {
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::core::Interface;
        let mut o = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
        // SAFETY: a feature structure of its size.
        let known = unsafe {
            host.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS12,
                (&raw mut o).cast(),
                size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS12>() as u32,
            )
        };
        known.is_ok() && o.RelaxedFormatCastingSupported.as_bool() && host.device.cast::<ID3D12Device10>().is_ok()
    })
}

/// Whether views placed over textures shaders write are read in place:
/// `VICTORY_ALIAS_CAST=1` on a host with relaxed format casting ([`relaxed`]);
/// off otherwise, and every such view is copied as before. Not an A/B
/// switch: a texture is castable or not from when it is made, and a slot
/// made of it stays so until the title writes the slot again.
#[cfg(windows)]
pub(crate) fn on() -> bool {
    #[cfg(test)]
    if FORCED.get() {
        return relaxed();
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if let Some(&on) = ON.get() {
        return on;
    }
    if std::env::var_os("VICTORY_ALIAS_CAST").is_none_or(|v| v != "1") {
        return *ON.get_or_init(|| false);
    }
    if crate::host::host().is_none() {
        return false;
    }
    *ON.get_or_init(|| {
        let relaxed = relaxed();
        if relaxed {
            tracing::info!("views placed over textures shaders write, in another format: read in place by a cast where the host can (VICTORY_ALIAS_CAST=1)");
        } else {
            tracing::warn!("VICTORY_ALIAS_CAST=1, but the host has no relaxed format casting: views placed over textures shaders write are copied as before");
        }
        relaxed
    })
}

/// The formats a host texture of host description `d` is made castable to:
/// none unless [`on`], and none but for a colour texture of one sample that
/// shaders write through unordered access (the title does not fill it).
#[cfg(windows)]
fn cast_list(d: &ResourceDesc) -> &'static [u32] {
    const DEPTH: u32 = 2;
    const UNORDERED: u32 = 4;
    if d.flags & UNORDERED == 0 || d.flags & DEPTH != 0 || d.dimension == BUFFER || d.sample_count > 1 || !on() {
        return &[];
    }
    castable_formats(d.format)
}

/// Counts for the log line ([`said`]): placed textures read in place by a
/// cast, placed textures copied as before while the switch is on, bytes of
/// copy buffers and placed copies not made, slots made by a cast, textures
/// the host would not make castable, and reads of a view whose slot was
/// made of another texture than the one there now.
#[cfg(windows)]
pub(crate) static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
#[cfg(windows)]
const IN_PLACE: usize = 0;
#[cfg(windows)]
const COPIED: usize = 1;
#[cfg(windows)]
const NOT_MADE: usize = 2;
#[cfg(windows)]
const SLOTS: usize = 3;
#[cfg(windows)]
const REFUSED: usize = 4;
#[cfg(windows)]
const STALE: usize = 5;

/// A host texture of host description `d` made castable to `list` (a
/// committed texture, in the common layout, which is the common state);
/// `None` if the host would not make it (said once): the caller makes it
/// without, as before.
#[cfg(windows)]
pub(super) fn make_castable(
    host: &crate::host::Host,
    heap: &windows::Win32::Graphics::Direct3D12::D3D12_HEAP_PROPERTIES,
    d: &ResourceDesc,
    clear: Option<&[u32; 5]>,
    list: &[u32],
) -> Option<windows::Win32::Graphics::Direct3D12::ID3D12Resource> {
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
    use windows::core::Interface;
    let device = host.device.cast::<ID3D12Device10>().ok()?;
    // SAFETY: the description has the host layout (checked size, same fields).
    let plain = unsafe { (&raw const *d).cast::<D3D12_RESOURCE_DESC>().read() };
    let desc = D3D12_RESOURCE_DESC1 {
        Dimension: plain.Dimension,
        Alignment: plain.Alignment,
        Width: plain.Width,
        Height: plain.Height,
        DepthOrArraySize: plain.DepthOrArraySize,
        MipLevels: plain.MipLevels,
        Format: plain.Format,
        SampleDesc: plain.SampleDesc,
        Layout: plain.Layout,
        Flags: plain.Flags,
        SamplerFeedbackMipRegion: D3D12_MIP_REGION::default(),
    };
    let formats: Vec<DXGI_FORMAT> = list.iter().filter(|&&f| f != d.format).map(|&f| DXGI_FORMAT(f as i32)).collect();
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: as for `CreateCommittedResource`; the clear value has the
    // same layout (format, then color or depth and stencil).
    let made = unsafe {
        device.CreateCommittedResource3(
            heap,
            crate::host::not_resident(),
            &desc,
            D3D12_BARRIER_LAYOUT_COMMON,
            clear.map(|v| std::ptr::from_ref(v).cast()),
            None::<&ID3D12ProtectedResourceSession>,
            Some(&formats),
            &mut texture,
        )
    };
    if let Err(e) = made {
        if COUNTS[REFUSED].fetch_add(1, Relaxed) == 0 {
            tracing::warn!(error = %e, desc = ?d, "the host would not make a texture shaders write castable: it is made as before, and views placed over it in another format are copied as before (said once; the count is on the line of views read in place)");
        }
        return None;
    }
    texture
}

/// [`make_castable`] with [`cast_list`]'s formats for `d`, and that list;
/// `None` for a texture of no such kind, or one the host would not make.
#[cfg(windows)]
pub(super) fn castable(
    host: &crate::host::Host,
    heap: &windows::Win32::Graphics::Direct3D12::D3D12_HEAP_PROPERTIES,
    d: &ResourceDesc,
    clear: Option<&[u32; 5]>,
) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, &'static [u32])> {
    let list = cast_list(d);
    if list.is_empty() {
        return None;
    }
    make_castable(host, heap, d, clear, list).map(|t| (t, list))
}

/// For a view of `this`, a texture made for a view the title placed in
/// memory, in format `view` (`None`: the view has no description and shows
/// the texture's own format): the title texture the host writes that lies
/// there ([`alias_of`]), its host copy and the format to view that copy in,
/// if the host can view it so ([`alias_read`]). Whether the switch is on is
/// not asked here.
#[cfg(windows)]
fn source(this: This, view: Option<u32>) -> Option<(This, std::sync::Arc<HostTexture>, u32)> {
    const DENY_SHADER_RESOURCE: u32 = 8;
    let source = alias_of(this)?;
    let format = pc_format(view.filter(|&f| f != 0).unwrap_or(resource(this).desc.format));
    let copy = host_copy(source)?;
    if copy.cast.is_empty() || copy.flags() & DENY_SHADER_RESOURCE != 0 {
        return None;
    }
    // SAFETY: a live texture.
    let own = unsafe { copy.texture.GetDesc() }.Format.0 as u32;
    match alias_read(own, copy.cast, format) {
        AliasRead::Copy => None,
        _ if view.is_none() && format != own => None,
        _ => Some((source, copy, format)),
    }
}

/// [`source`] while the switch is [`on`]; `None` otherwise.
#[cfg(all(test, windows))]
pub(crate) fn cast_source(this: This, view: Option<u32>) -> Option<(This, std::sync::Arc<HostTexture>, u32)> {
    if !on() {
        return None;
    }
    source(this, view)
}

/// Of placed textures, the texture shaders write that the last slot made
/// by a cast was made of ([`slot`]).
#[cfg(windows)]
static CAST_SLOTS: std::sync::Mutex<Option<std::collections::HashMap<usize, usize>>> = std::sync::Mutex::new(None);

/// Placed textures a slot was made of their own copy while the switch was
/// on ([`slot`]): what is written to the texture under them goes on being
/// copied into that copy ([`Read::Both`]). Never taken out (a texture freed
/// and another made at its object's address is copied as before: no harm).
#[cfg(windows)]
static PLAIN: std::sync::Mutex<Option<std::collections::HashSet<usize>>> = std::sync::Mutex::new(None);

/// Whether `this` is a placed texture of the kind a view over a texture
/// shaders write is ([`alias_of`]): placed, filled from title memory, of a
/// width some format can be cast to.
#[cfg(windows)]
fn could_alias(this: This) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    if this.is_null() {
        return false;
    }
    let r = resource(this);
    r.host.placed.load(Relaxed) && fills(&r.desc) && !castable_formats(pc_format(r.desc.format)).is_empty()
}

/// A slot is being made with a shader view of `this` in format `view`
/// (`crate::descriptor::host` `make_twinned`): the written texture to make
/// it of, and the format, if it is read in place; `None` (it is made of
/// `this`'s own copy, as before) otherwise, and such a placed texture is
/// noted as shown by its own copy ([`PLAIN`]).
#[cfg(windows)]
pub(crate) fn slot(this: This, view: Option<u32>) -> Option<(std::sync::Arc<HostTexture>, u32)> {
    if !on() {
        return None;
    }
    match source(this, view) {
        Some((source, copy, format)) => {
            let mut slots = CAST_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
            slots.get_or_insert_with(Default::default).insert(this as usize, source as usize);
            COUNTS[SLOTS].fetch_add(1, Relaxed);
            Some((copy, format))
        }
        None => {
            if could_alias(this) {
                PLAIN.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert(this as usize);
            }
            None
        }
    }
}

/// Whether some slot shows the own copy of placed texture `this` ([`PLAIN`]).
#[cfg(windows)]
fn plain(this: This) -> bool {
    PLAIN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|set| set.contains(&(this as usize)))
}

/// Whether a slot of the view heap that shows placed texture `this` in
/// format `view` shows the texture shaders write itself, by a cast, and
/// nothing else: the pass that brings such slots' textures up to date
/// (`draw.rs` `heap_textures`) makes no copy of `this` for it.
#[cfg(windows)]
pub(crate) fn shown_in_place(this: This, view: Option<u32>) -> bool {
    on() && could_alias(this) && !plain(this) && source(this, view).is_some()
}

#[cfg(windows)]
thread_local! {
    /// The textures the draw being bound reads in place through a cast
    /// ([`read`]) and those it writes through unordered access, as far as
    /// it went: one state cannot serve both.
    static USES: std::cell::RefCell<(Vec<usize>, Vec<usize>)> = const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
}

/// A draw or dispatch is bound from here on ([`USES`]).
#[cfg(windows)]
pub(crate) fn bound() {
    if !on() {
        return;
    }
    USES.with_borrow_mut(|(read, written)| {
        read.clear();
        written.clear();
    });
}

/// The draw being bound writes `this` through unordered access ([`USES`]).
#[cfg(windows)]
pub(crate) fn written(this: This) {
    if !on() {
        return;
    }
    USES.with_borrow_mut(|(_, written)| {
        if !written.contains(&(this as usize)) {
            written.push(this as usize);
        }
    });
}

/// `source`, read in place through a cast, goes to the shader read state,
/// unless the draw being bound writes it too: the write must be made, and
/// the read is then of a texture in the write state (as the console's own
/// view reads it, in whatever state its barriers left).
#[cfg(windows)]
fn read_state(list: &crate::host::HostList, source: This) {
    const SHADER_RESOURCE: u32 = 0x40 | 0x80;
    let both = USES.with_borrow_mut(|(read, written)| {
        if !read.contains(&(source as usize)) {
            read.push(source as usize);
        }
        written.contains(&(source as usize))
    });
    if !both {
        crate::list::ensure_state(list, source, SHADER_RESOURCE);
    }
}

/// A shader reads placed texture `placed` through a view in format `view`
/// (`draw.rs` `readable`). True if that is seen to here: the texture
/// shaders write under it is read in place ([`Read::InPlace`]), or also
/// copied into `placed`'s own copy for the slots that show that
/// ([`Read::Both`]). False (the caller goes on as before) with the switch
/// off, for a texture no shader writes under, and where the host cannot
/// cast the view's format.
#[cfg(windows)]
pub(crate) fn read(list: &crate::host::HostList, placed: This, view: Option<u32>) -> bool {
    const SHADER_RESOURCE: u32 = 0x40 | 0x80;
    if !on() || alias_of(placed).is_none() {
        return false;
    }
    let cast = source(placed, view);
    let kind = read_kind(cast.is_some(), plain(placed));
    let Some((source, copy, _)) = cast else {
        noted(placed, Read::Copy, 0);
        return false;
    };
    // A slot made by a cast of a texture that is not the one there now
    // shows the older one until the title writes the slot again.
    let made_of = CAST_SLOTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|s| s.get(&(placed as usize)).copied());
    if made_of.is_some_and(|made_of| made_of != source as usize) && COUNTS[STALE].fetch_add(1, Relaxed) == 0 {
        tracing::warn!(view = ?placed, texture = ?source, "a slot made by a cast shows an older texture than the one shaders write there now, until the title writes the slot again (said once; counted)");
    }
    if kind == Read::Both {
        let copied = crate::texture::alias(list, placed, source);
        read_state(list, source);
        noted(placed, kind, 0);
        if copied {
            crate::list::ensure_state(list, placed, SHADER_RESOURCE);
        }
        return copied;
    }
    // What is not made for it: the copy buffer and the placed copy, each
    // as big as the written texture, if neither was made before.
    let not_made = copy.bytes * (u64::from(!crate::texture::alias_buffer_made(placed)) + u64::from(made_copy(placed).is_none()));
    noted(placed, kind, not_made);
    read_state(list, source);
    true
}

/// Placed textures counted on the log line, by how they were read first.
#[cfg(windows)]
static NOTED: std::sync::Mutex<Option<std::collections::HashSet<(usize, bool)>>> = std::sync::Mutex::new(None);

/// Counts placed texture `placed`, read as `kind` (once each way), and
/// says the counts at the first ones and then at powers of two.
#[cfg(windows)]
fn noted(placed: This, kind: Read, not_made: u64) {
    let in_place = kind == Read::InPlace;
    let new = NOTED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Default::default).insert((placed as usize, in_place));
    if !new {
        return;
    }
    COUNTS[NOT_MADE].fetch_add(not_made, Relaxed);
    let n = COUNTS[if in_place { IN_PLACE } else { COPIED }].fetch_add(1, Relaxed) + 1;
    if n <= 16 || n.is_power_of_two() {
        said();
    }
}

/// The log line of [`COUNTS`].
#[cfg(windows)]
fn said() {
    let c = |i: usize| COUNTS[i].load(Relaxed);
    tracing::info!(
        in_place = c(IN_PLACE),
        copied = c(COPIED),
        not_made_mb = c(NOT_MADE) >> 20,
        slots = c(SLOTS),
        refused = c(REFUSED),
        stale = c(STALE),
        "views placed over textures shaders write, in another format (VICTORY_ALIAS_CAST): {} read in place by a cast, {} copied as before, {} MB of copy buffers and copies not made, {} slots made by a cast, {} textures the host would not make castable, {} reads of a slot made of an older texture",
        c(IN_PLACE),
        c(COPIED),
        c(NOT_MADE) >> 20,
        c(SLOTS),
        c(REFUSED),
        c(STALE)
    );
}

#[cfg(test)]
mod tests {
    use super::super::{DEPTH_FORMATS, element};
    use super::*;

    #[test]
    fn castable_formats_are_of_one_width() {
        // R32_UINT, the title's packed light, reaches R9G9B9E5 and the other
        // 32-bit colour formats; its typeless family keys the same set.
        let w32 = castable_formats(42);
        assert!(w32.contains(&67) && w32.contains(&26) && w32.contains(&28) && w32.contains(&87));
        assert_eq!(castable_formats(39), w32);
        assert_eq!(castable_formats(67), w32);
        // Every set: one width, no typeless format, no depth or planar one.
        for f in [2, 10, 42, 49, 61] {
            let set = castable_formats(f);
            let width = element(f).unwrap();
            for &g in set {
                assert_eq!(element(g), Some(width), "{g} in the set of {f}");
                assert!(!(family(g) == g && family(g + 1) == g), "typeless {g}");
                assert!(DEPTH_FORMATS.iter().all(|&(d, _)| d != g), "depth {g}");
            }
        }
        // Depth, compressed, video and the console's own formats: none.
        for f in [40, 45, 55, 20, 71, 98, 107, 116, 189, 0] {
            assert!(castable_formats(f).is_empty(), "{f}");
        }
    }

    #[test]
    fn alias_reads_choose_same_cast_or_copy() {
        let w32 = castable_formats(42);
        assert_eq!(alias_read(42, w32, 42), AliasRead::Same);
        assert_eq!(alias_read(42, w32, 67), AliasRead::Cast);
        assert_eq!(alias_read(42, w32, 41), AliasRead::Cast);
        // A texture made without castable formats (the host would not, or
        // the switch is off): copied.
        assert_eq!(alias_read(42, &[], 67), AliasRead::Copy);
        // Of another width, or typeless, or no format: copied.
        assert_eq!(alias_read(42, w32, 10), AliasRead::Copy);
        assert_eq!(alias_read(42, w32, 39), AliasRead::Copy);
        assert_eq!(alias_read(42, w32, 0), AliasRead::Copy);
        // A typeless texture: its own family as it is, others cast.
        let t32 = castable_formats(27);
        assert_eq!(alias_read(27, t32, 28), AliasRead::Same);
        assert_eq!(alias_read(27, t32, 29), AliasRead::Same);
        assert_eq!(alias_read(27, t32, 42), AliasRead::Cast);
        // 64-bit: R32G32_UINT read as half floats.
        assert_eq!(alias_read(17, castable_formats(17), 10), AliasRead::Cast);
    }

    /// A slot made of the placed texture's own copy (before the written
    /// texture was known there) keeps the copy going; formats that cannot
    /// be cast are copied whatever the slots.
    #[test]
    fn slots_made_before_keep_the_copy() {
        assert_eq!(read_kind(true, false), Read::InPlace);
        assert_eq!(read_kind(true, true), Read::Both);
        assert_eq!(read_kind(false, false), Read::Copy);
        assert_eq!(read_kind(false, true), Read::Copy);
    }
}

/// On the real card: an R32_UINT texture made castable to R9G9B9E5 is
/// written through an unordered view and read through an R9G9B9E5 view of
/// itself, as a placed view over the title's packed light is read with the
/// switch on. Says whether this card and driver make such a texture.
#[cfg(all(test, windows))]
mod gpu_tests {
    use super::super::{HeapProperties, RESOURCE_IIDS, create_at_address, create_committed, resource_release};
    use super::*;
    use crate::object::S_OK;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    /// A packed light word of texel `i`: three 9-bit mantissas and a 5-bit
    /// shared exponent, all different from texel to texel.
    fn word(i: u32) -> u32 {
        let (r, g, b) = ((i * 37 + 1) & 511, (i * 91 + 7) & 511, (i * 13 + 300) & 511);
        let e = i % 20 + 5;
        r | g << 9 | b << 18 | e << 27
    }

    /// What R9G9B9E5 reads of `w`: each mantissa times 2 to the exponent
    /// less 15, less 9 for the mantissa's bits (exact in a float).
    fn decoded(w: u32) -> [f32; 3] {
        let scale = 2f32.powi((w >> 27) as i32 - 24);
        [(w & 511) as f32 * scale, (w >> 9 & 511) as f32 * scale, (w >> 18 & 511) as f32 * scale]
    }

    #[test]
    fn packed_light_words_decode() {
        assert_eq!(decoded(256 | 128 << 9 | 64 << 18 | 16 << 27), [1.0, 0.5, 0.25]);
        assert_eq!(decoded(word(0)), [2f32.powi(-19), 7.0 * 2f32.powi(-19), 300.0 * 2f32.powi(-19)]);
    }

    fn texture(format: u32, flags: u32) -> ResourceDesc {
        ResourceDesc {
            dimension: 3,
            alignment: 0,
            width: 4,
            height: 4,
            depth_or_array_size: 1,
            mip_levels: 1,
            format,
            sample_count: 1,
            sample_quality: 0,
            layout: 0,
            flags,
        }
    }

    const SOURCE: &str = r#"
#define RS "DescriptorTable(UAV(u0), SRV(t0)), UAV(u1)"
RWTexture2D<uint> words : register(u0);
Texture2D<float4> light : register(t0);
RWByteAddressBuffer read_out : register(u1);
[RootSignature(RS)]
[numthreads(4, 4, 1)]
void write_words(uint3 id : SV_DispatchThreadID) {
    words[id.xy] = WORDS[id.y * 4 + id.x];
}
[RootSignature(RS)]
[numthreads(4, 4, 1)]
void read_light(uint3 id : SV_DispatchThreadID) {
    float3 c = light.Load(int3(id.xy, 0)).rgb;
    read_out.Store3((id.y * 4 + id.x) * 12, asuint(c));
}
"#;

    #[test]
    fn this_card_reads_packed_light_in_place_through_a_cast() {
        use std::sync::atomic::Ordering::Relaxed;
        use windows::core::s;
        let Some(host) = crate::host::host() else {
            println!("ALIAS_CAST: no host GPU here");
            return;
        };
        // SAFETY: plain queries.
        let adapter = unsafe {
            use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter3, IDXGIFactory4};
            CreateDXGIFactory2::<IDXGIFactory4>(DXGI_CREATE_FACTORY_FLAGS(0))
                .and_then(|f| f.EnumAdapterByLuid::<IDXGIAdapter3>(host.device.GetAdapterLuid()))
                .and_then(|a| a.GetDesc1())
                .map(|d| String::from_utf16_lossy(&d.Description).trim_end_matches('\0').to_string())
                .unwrap_or_default()
        };
        println!(
            "ALIAS_CAST: card {adapter:?}; relaxed format casting on this card and driver: {}",
            if relaxed() { "yes" } else { "no" }
        );
        FORCED.set(true);
        let null = std::ptr::null();
        let properties = HeapProperties { kind: 1, cpu_pages: 0, pool: 0, creation_nodes: 0, visible_nodes: 0 };
        let (mut source, mut view) = (null, null);
        assert_eq!(
            create_committed(null, &properties, 0, &texture(42, 4), 0, null.cast(), &RESOURCE_IIDS[0], &mut source),
            S_OK
        );
        assert_eq!(
            create_at_address(
                null,
                resource(source).data() as u64,
                &texture(67, 0),
                0,
                null.cast(),
                &RESOURCE_IIDS[0],
                &mut view
            ),
            S_OK
        );
        resource(view).host.placed.store(true, Relaxed);
        assert_eq!(alias_of(view), Some(source));
        let copy = host_copy(source).unwrap();
        if copy.cast.is_empty() {
            // The host would not: the view is copied as before.
            println!(
                "ALIAS_CAST: this card and driver REFUSED an R32_UINT texture castable to R9G9B9E5 (refusals {}): the copy stays",
                COUNTS[REFUSED].load(Relaxed)
            );
            assert!(cast_source(view, Some(67)).is_none());
            let list = host.new_list().unwrap();
            assert!(crate::texture::alias(&list, view, source), "the copy the refusal falls back to");
            list.close();
            host.execute(&[&list]);
            FORCED.set(false);
            resource_release(view);
            resource_release(source);
            return;
        }
        println!("ALIAS_CAST: this card and driver ACCEPTED an R32_UINT texture castable to R9G9B9E5");
        assert!(copy.cast.contains(&67));
        // (Made in the common layout: the common state.)
        assert_eq!(copy.state.load(Relaxed), 0);
        let (found, cast_copy, format) = cast_source(view, Some(67)).unwrap();
        assert_eq!((found, format), (source, 67));
        assert!(std::sync::Arc::ptr_eq(&copy, &cast_copy));

        let words: Vec<String> = (0..16).map(|i| format!("{:#x}", word(i))).collect();
        let source_text = format!("static const uint WORDS[16] = {{ {} }};\n{SOURCE}", words.join(", "));
        let write = crate::host::compile(&source_text, s!("write_words"), s!("cs_5_1")).unwrap();
        let read_code = crate::host::compile(&source_text, s!("read_light"), s!("cs_5_1")).unwrap();
        let device = &host.device;
        // SAFETY: plain creations; descriptors of live resources in our
        // own heap; an open list; the readback is read after the list ran.
        unsafe {
            let root: ID3D12RootSignature = device.CreateRootSignature(0, &write).unwrap();
            let pipeline = |code: &[u8]| -> ID3D12PipelineState {
                device
                    .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                        pRootSignature: std::mem::transmute_copy(&root),
                        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                        ..Default::default()
                    })
                    .unwrap()
            };
            let (writer, reader) = (pipeline(&write), pipeline(&read_code));
            let heap: ID3D12DescriptorHeap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 2,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                })
                .unwrap();
            let step = u64::from(device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV));
            let cpu = heap.GetCPUDescriptorHandleForHeapStart();
            device.CreateUnorderedAccessView(
                &copy.texture,
                None,
                Some(&D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_UINT,
                    ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                }),
                cpu,
            );
            // The view a slot over the placed texture is made as.
            let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT(format as i32),
                ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                Shader4ComponentMapping: 5768,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1, PlaneSlice: 0, ResourceMinLODClamp: 0.0 },
                },
            };
            device.CreateShaderResourceView(
                &cast_copy.texture,
                Some(&srv),
                D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + step as usize },
            );
            let buffer = |kind, flags, state| {
                let mut b: Option<ID3D12Resource> = None;
                device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES { Type: kind, ..Default::default() },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                            Width: 256,
                            Height: 1,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                            Flags: flags,
                            ..Default::default()
                        },
                        state,
                        None,
                        &mut b,
                    )
                    .unwrap();
                b.unwrap()
            };
            let out = buffer(
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            let readback = buffer(D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COPY_DEST);

            let list = host.new_list().unwrap();
            let l = &list.list;
            l.SetDescriptorHeaps(&[Some(heap.clone())]);
            l.SetComputeRootSignature(&root);
            l.SetComputeRootDescriptorTable(0, heap.GetGPUDescriptorHandleForHeapStart());
            l.SetComputeRootUnorderedAccessView(1, out.GetGPUVirtualAddress());
            // Written through unordered access, as the title's shaders do...
            bound();
            const UNORDERED_ACCESS: u32 = 0x8;
            crate::list::ensure_state(&list, source, UNORDERED_ACCESS);
            written(source);
            l.SetPipelineState(&writer);
            l.Dispatch(1, 1, 1);
            // ...then, in the same list, read through the placed view: in
            // place, the written texture put in the read state.
            bound();
            assert!(read(&list, view, Some(67)), "read in place");
            l.SetPipelineState(&reader);
            l.Dispatch(1, 1, 1);
            l.ResourceBarrier(&[crate::host::transition(
                &out,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            l.CopyBufferRegion(&readback, 0, &out, 0, 192);
            list.close();
            host.execute(&[&list]);

            let mut mapped = std::ptr::null_mut();
            readback.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 192 }), Some(&mut mapped)).unwrap();
            let got: Vec<f32> = std::slice::from_raw_parts(mapped.cast::<f32>(), 48).to_vec();
            readback.Unmap(0, None);
            let wanted: Vec<f32> = (0..16).flat_map(|i| decoded(word(i))).collect();
            let right = got.iter().zip(&wanted).all(|(a, b)| a.to_bits() == b.to_bits());
            println!(
                "ALIAS_CAST: the R9G9B9E5 view of the written R32_UINT texture read {} values",
                if right { "the RIGHT" } else { "WRONG" }
            );
            // Neither the placed texture's own copy nor a copy buffer.
            assert!(made_copy(view).is_none(), "the placed texture got a copy");
            assert!(!crate::texture::alias_buffer_made(view), "a copy buffer was made");
            FORCED.set(false);
            resource_release(view);
            resource_release(source);
            assert_eq!(got, wanted, "texels read through the cast");
        }
    }

    /// A slot made of the placed texture's own copy (here: in a format the
    /// written texture cannot be cast to, as a slot made before that texture
    /// was there is) keeps the copy into that copy going, beside the read
    /// in place; with no slot made so, a view of a format that cannot be cast
    /// is copied as before.
    #[test]
    fn a_slot_of_the_placed_copy_keeps_the_copy() {
        use std::sync::atomic::Ordering::Relaxed;
        let Some(host) = crate::host::host() else { return };
        if !relaxed() {
            return;
        }
        FORCED.set(true);
        let null = std::ptr::null();
        let properties = HeapProperties { kind: 1, cpu_pages: 0, pool: 0, creation_nodes: 0, visible_nodes: 0 };
        let (mut source, mut view) = (null, null);
        assert_eq!(
            create_committed(null, &properties, 0, &texture(42, 4), 0, null.cast(), &RESOURCE_IIDS[0], &mut source),
            S_OK
        );
        assert_eq!(
            create_at_address(
                null,
                resource(source).data() as u64,
                &texture(67, 0),
                0,
                null.cast(),
                &RESOURCE_IIDS[0],
                &mut view
            ),
            S_OK
        );
        resource(view).host.placed.store(true, Relaxed);
        if host_copy(source).unwrap().cast.is_empty() {
            FORCED.set(false);
            resource_release(view);
            resource_release(source);
            return;
        }
        let list = host.new_list().unwrap();
        // R16G16B16A16_FLOAT is of another width than the written texture's:
        // it cannot be cast, and its slot is made of the placed copy.
        assert!(slot(view, Some(10)).is_none());
        assert!(plain(view));
        bound();
        assert!(!read(&list, view, Some(10)), "a format of another width: the caller copies");
        // The R9G9B9E5 slot now: in place, and the copy for the slot above.
        assert!(slot(view, Some(67)).is_some());
        bound();
        assert!(read(&list, view, Some(67)), "read in place and copied");
        assert!(crate::texture::alias_buffer_made(view), "the copy for the slot made of the placed copy");
        assert!(made_copy(view).is_some());
        list.close();
        host.execute(&[&list]);
        FORCED.set(false);
        resource_release(view);
        resource_release(source);
    }
}
