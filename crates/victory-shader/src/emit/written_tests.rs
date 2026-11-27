//! What a translated program can write through ([`super::Written`]): synthetic
//! GFX10 programs lowered to DXIL (nothing runs on a GPU), and the record of
//! `Shader::op` on its own.

use super::bitcode::Attr;
use super::shader::{Named, Shader};
use super::{Container, HostShader, Written, emit};
use crate::native::{ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource};
use crate::{io, ir, resource, structure};

fn param(root: RootType, user_data: u8, slot: u8) -> RootParam {
    RootParam {
        root,
        table_offset_dwords: 0,
        sgprs: if root == RootType::Constants { 4 } else { 1 },
        base_register: 0,
        user_data,
        slot,
    }
}

/// A raw UAV at dword `at` of the table of root parameter `slot`, whose
/// address is in user SGPR `user_data`.
fn uav(at: u32, user_data: u8, slot: u8) -> UsedResource {
    UsedResource {
        kind: ResourceType::Uav,
        root: RootType::Table,
        table_offset_dwords: at,
        lower_bound: 0,
        stride: 4,
        dwords: 4,
        user_data,
        slot,
    }
}

/// Translates a wave32 compute program of 32 threads.
fn translate(words: &[u32], layout: Vec<RootParam>, used: Vec<UsedResource>, sgprs: u32) -> HostShader {
    let native = NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 8,
        layout,
        used,
        io: StageIo::Cs(ComputeIo { rsrc2: sgprs << 1, threads: [32, 1, 1] }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    };
    let p = ir::build(&native.code, native.wave64, native.vgprs).expect("ir::build");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st)).expect("track");
    let io = io::raise(&p, &native).expect("io::raise");
    let bytes = crate::dxbc::build(&[]);
    emit(&Container::parse(&bytes).unwrap(), &native, &p, &st, &io, &res).expect("translates")
}

/// Root constants in s[0:3], the table of root parameter 1 in s4; three raw
/// UAVs at its descriptors 0, 1 and 2, in s[8:11], s[12:15], s[16:19].
fn three_views(body: &[u32]) -> HostShader {
    let head = [
        0xBE85_0380, // s_mov_b32 s5, 0
        0xF408_0202,
        0xFA00_0000, // s_load_dwordx4 s[8:11], s[4:5], 0x0
        0xF408_0302,
        0xFA00_0020, // s_load_dwordx4 s[12:15], s[4:5], 0x20
        0xF408_0402,
        0xFA00_0040, // s_load_dwordx4 s[16:19], s[4:5], 0x40
        0x340E_0082, // v_lshlrev_b32 v7, 2, v0
    ];
    let words = [&head[..], body, &[0xBF81_0000]].concat(); // s_endpgm
    translate(
        &words,
        vec![param(RootType::Constants, 0, 0), param(RootType::Table, 4, 1)],
        vec![uav(0, 4, 1), uav(8, 4, 1), uav(16, 4, 1)],
        5,
    )
}

/// A load from the first view and a store to the second: only the second is
/// written; an atomic that returns the old value writes the third.
#[test]
fn only_the_views_stored_through_are_written() {
    let shader = three_views(&[
        0xE030_1000,
        0x8002_0107, // buffer_load_dword v1, v7, s[8:11], 0 offen
        0xE070_1000,
        0x8003_0107, // buffer_store_dword v1, v7, s[12:15], 0 offen
    ]);
    let w = &shader.written;
    assert_eq!(*w, Written { table_views: vec![(1, 1)], ..Written::default() });
    assert!(!w.table_view(1, 0) && w.table_view(1, 1) && !w.table_view(1, 2));
    assert!(!w.table(1), "no view is picked in the table");

    let shader = three_views(&[
        0xE030_1000,
        0x8002_0107, // buffer_load_dword v1, v7, s[8:11], 0 offen
        0xE0C8_5000,
        0x8004_0107, // buffer_atomic_add v1, v7, s[16:19], 0 offen glc
        0xE070_1000,
        0x8003_0107, // buffer_store_dword v1, v7, s[12:15], 0 offen
    ]);
    let mut views = shader.written.table_views.clone();
    views.sort_unstable();
    assert_eq!(views, [(1, 1), (1, 2)]);
    assert!(!shader.written.any);
}

/// A view the program picks in the table at an index it computes (from a
/// root constant here) may be any of the table's.
#[test]
fn a_view_picked_in_a_table_is_any_of_the_tables() {
    let words = [
        0xBE85_0380, // s_mov_b32 s5, 0
        0x8F06_8500, // s_lshl_b32 s6, s0, 5
        0xF408_0402,
        0x0C00_0000, // s_load_dwordx4 s[16:19], s[4:5], s6
        0x340E_0082, // v_lshlrev_b32 v7, 2, v0
        0xE070_1000,
        0x8004_0107, // buffer_store_dword v1, v7, s[16:19], 0 offen
        0xBF81_0000, // s_endpgm
    ];
    let shader = translate(
        &words,
        vec![param(RootType::Constants, 0, 0), param(RootType::Table, 4, 1)],
        vec![uav(0, 4, 1), uav(8, 4, 1)],
        5,
    );
    assert_eq!(shader.written, Written { tables: vec![1], ..Written::default() });
    assert!(shader.written.table_view(1, 0) && shader.written.table_view(1, 1) && !shader.written.root(1));
}

/// A program that only reads writes nothing.
#[test]
fn loads_and_sizes_write_nothing() {
    let shader = three_views(&[
        0xE030_1000,
        0x8002_0107, // buffer_load_dword v1, v7, s[8:11], 0 offen
        0xE030_1000,
        0x8003_0207, // buffer_load_dword v2, v7, s[12:15], 0 offen
    ]);
    assert_eq!(shader.written, Written::default());
}

/// The table at s0 (descriptor 2 in s[20:23]) and the view heap at s1 (slot 1
/// in s[24:27]); `body` follows.
fn table_and_heap(body: &[u32]) -> HostShader {
    let head = [
        0xBE82_0300, // s_mov_b32 s2, s0
        0xBE83_0380, // s_mov_b32 s3, 0
        0xF408_0501,
        0xFA00_0040, // s_load_dwordx4 s[20:23], s[2:3], 64
        0xBE86_0301, // s_mov_b32 s6, s1
        0xBE87_0380, // s_mov_b32 s7, 0
        0xBE8C_03A0, // s_mov_b32 s12, 32
        0xF408_0603,
        0x1800_0000, // s_load_dwordx4 s[24:27], s[6:7], s12
        0x7E08_0280, // v_mov_b32 v4, 0
    ];
    let words = [&head[..], body, &[0xBF81_0000]].concat(); // s_endpgm
    translate(
        &words,
        vec![param(RootType::Table, 0, 0), param(RootType::ResourceHeap, 1, 1)],
        vec![uav(16, 0, 0)],
        2,
    )
}

/// A store through a view picked from the view heap may reach any view, the
/// table's too: every view is written. Only reading it leaves the rule to
/// the table's views.
#[test]
fn a_view_picked_from_the_heap_keeps_every_view_written() {
    let shader = table_and_heap(&[
        0xE030_0000,
        0x8005_0500, // buffer_load_dword v5, off, s[20:23], 0
        0xE070_0000,
        0x8006_0400, // buffer_store_dword v4, off, s[24:27], 0
    ]);
    assert!(shader.written.any, "{:?}", shader.written);
    assert!(shader.written.table_view(0, 2) && shader.written.root(3) && shader.written.table(0));

    let shader = table_and_heap(&[
        0xE030_0000,
        0x8006_0500, // buffer_load_dword v5, off, s[24:27], 0
        0xE070_0000,
        0x8005_0400, // buffer_store_dword v4, off, s[20:23], 0
    ]);
    assert_eq!(shader.written, Written { table_views: vec![(0, 2)], ..Written::default() });
}

/// The record itself: root views by slot (DexNom/VIctory bc3cd4b's test,
/// `written_root_uavs`), reads (loads, size queries) left out; a handle that
/// names no view of the title, or a table view picked at a computed index.
#[test]
fn stores_and_atomics_through_a_handle_write_what_it_names() {
    let mut s = Shader::new(false);
    let input = s.root_uav_handle(1);
    let output = s.root_uav_handle(2);
    let counter = s.root_uav_handle(3);
    let (zero, one, mask, align) = (s.m.i32(0), s.m.i32(1), s.m.i8(1), s.m.i32(4));
    let undef = s.m.undef(s.t.i32);
    let (b, res, void, i32t) = (s.entry, s.t.res_ret, s.t.void, s.t.i32);
    for handle in [input, output] {
        s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res, 139, &[handle, zero, undef, mask, align]);
    }
    s.op(b, "getDimensions", Attr::ReadOnly, res, 72, &[input, undef]);
    assert_eq!(s.written, Written::default());
    s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[output, zero, undef, one, undef, undef, undef, mask, align]);
    s.op(b, "atomicBinOp.i32", Attr::NoUnwind, i32t, 78, &[counter, zero, zero, undef, undef, one]);
    s.op(b, "atomicCompareExchange.i32", Attr::NoUnwind, i32t, 79, &[counter, zero, undef, undef, zero, one]);
    assert_eq!(s.written, Written { root_uavs: vec![2, 3], ..Written::default() });
    assert!(!s.written.root(1) && s.written.root(2) && s.written.root(3));

    // A table view picked at a computed index: any of that table's.
    let picked = s.heap_handle(b, zero, false, false, (11 | 0x1000, 0));
    s.name_view(picked, &[Named::Table(4)]);
    s.op(b, "rawBufferStore.i32", Attr::NoUnwind, void, 140, &[picked, zero, undef, one, undef, undef, undef, mask, align]);
    assert!(s.written.table(4) && s.written.table_view(4, 7) && !s.written.table(5) && !s.written.any);

    // A heap handle no view is known for: every view.
    let unknown = s.heap_handle(b, one, false, false, (11 | 0x1000, 0));
    s.op(b, "rawBufferLoad.f32", Attr::ReadOnly, res, 139, &[unknown, zero, undef, mask, align]);
    assert!(!s.written.any, "a load is no write");
    s.op(b, "atomicBinOp.i32", Attr::NoUnwind, i32t, 78, &[unknown, zero, zero, undef, undef, one]);
    assert!(s.written.any && s.written.root(1) && s.written.table_view(5, 0));
}
