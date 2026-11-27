# VIctory on an RX 9070 XT, 32 GB

A fork of [VIctory](https://github.com/Marvisak/VIctory), a compatibility layer
that runs an Xbox Series title natively on Windows from files the user supplies.
This one starts from [avatarmanz/VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX)
and is worked on and measured on a smaller PC: a Radeon RX 9070 XT (16 GB) and
32 GB of RAM.

## The goal

**The Series X version at 4K output with ray tracing on, looking the way it does
on the Xbox**, on a PC with 32 GB of RAM and a 16 GB card.

In this order:

1. **A correct picture.** Textures and models reach full detail and stay there
   (no pop-in or pop-out, no flickering trees), and lighting is right: not too
   dark, not too bright, no flicker.
2. **Then the frame rate:** 30 fps or more, then as high a frame rate and as low
   frame times as the PC allows.
3. **Then memory:** room to spare on 32 GB.

The console shares one memory between its processor and its graphics chip; a PC
with a card of its own has two. The layer keeps copies of title memory on the
card and brings changes over in both directions, and most of a frame goes there.
The work here is on that: what can be read by the card in place, what is better
mirrored on the card, and what each copy costs.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's developer
or publisher.

## Where it stands (2026-11-27)

Tested on one machine only: Windows 11, Ryzen 7 7800X3D, 32 GB RAM, Radeon
RX 9070 XT 16 GB. Series X profile, 3840x2160 output, in the open world, with the
settings `scripts\play.ps1` sets.

| | Frame | Memory |
|---|---|---|
| Ray tracing off, standing still | 55-60 ms (17-18 fps) | 28-32 GB private, 11-12 GB on the card |
| Ray tracing on (`-RayTracing`) | about 88 ms (11 fps) | the same |
| Menus, loading screens | 33 ms (30 fps) | |

It was 70-73 ms a frame (14 fps) on this PC with the settings of the fork it
started from. What sets the frame is the one thread that prepares and submits
the title's work to the card (about 50 of the 56 ms); the card is busy about
40 ms of a frame and has room.

Fixed here:

- **Props, plants and trees missing in a band of distance (about 10-20 m), with
  flickering shadows there.** A level-of-detail list that does not begin on 16
  bytes was read through a null view when it was kept for a recording, so every
  instance of the middle levels was drawn at instance 0's place with its pixels
  killed. The view is now moved as it is elsewhere (`VICTORY_LIST_TWINS_MOVE`,
  on). On AMD this is in the base too.
- **Shader writes in the first part of a big buffer never came back to title
  memory:** the compare of a shader-written range of 32 MiB or more on several
  threads left its first slice out.
- **The clamp of each indirect draw alone is not needed after the first fix**
  (`VICTORY_PORT_CONSTANTS_ORDER=0`): it cost 45 ms a frame on this PC.
- **The RDNA 4 shader compiler no longer crashes** on the pipelines it did (43
  of them here), by a pull request to the upstream project.

What is known to be wrong:

- **Without ray tracing, vehicles and some props in shade are near black.** The
  stand-in for the title's traced light does not reach their paint. With
  `-RayTracing` they are lit.
- **With ray tracing, some of the structures the title's rays walk are wrong**
  (about 150-200 stray pages a frame). Left alone that gives black rooms and
  black patches on shaded walls; `-RayTracing` therefore keeps the traced light
  within a band of the stand-in's estimate (`VICTORY_AMBIENT_RT=0.7,1.5`), which
  covers it and does not mend it. White specks show indoors.
- Black triangles hang from the open rear doors of some vans.
- Frames get longer for stretches while the title streams as you move.
- **Memory is tight on 32 GB:** under 1.5 GB of commit is left in play, and a
  run ends when the system refuses more. Every megabyte in the card's memory is
  charged as commit too. Restart Windows before a long session, or give it a
  page file of 32 GB or more.
- The first run of a new build stutters while the driver makes pipelines
  (`victory warm` makes them ahead), and the world takes long to load in.

Measured and not worth it on this PC, so left off: `VICTORY_PORT_CBV`,
`VICTORY_PORT_GUARD`, `VICTORY_PORT_JOURNAL`, `VICTORY_WIDE_SPIN`,
`VICTORY_LANE_CORE`, `VICTORY_WIDE_THREADS`, `VICTORY_WRITTEN_VIEWS`,
`VICTORY_PORT_RT`, a bigger share of the card for windows
(`VICTORY_WINDOWS_BAR_PCT`). Mapping title pages lazily, as another project
does, would save little here: 85 % of the views the card's page mappings make
are touched, and a mapping call takes 3 to 8 microseconds in play.

### Switches

`scripts\play.ps1` sets what this fork is played with; `-More @{NAME='value'}`
adds or overrides. Every `VICTORY_...` switch is described in a comment where it
is read.

| Switch | What it does |
|---|---|
| `-RayTracing` | The title's own ray-traced indirect light, kept in a band of the stand-in's estimate; about a third slower |
| `-Safe` | Without the newer, faster ways: the first thing to try when something is wrong |
| `VICTORY_PORT_CONSTANTS=1` (set) | The title's 185 MB graphics heap is read by the card where the title writes it |
| `VICTORY_CARD_BUFFERS_MIN_MB=2` (set) | Buffers from 2 MiB are compared on the card instead of on the processor |
| `VICTORY_PANEL=1` | The run's numbers on the picture (F3 shows and hides it): frame and submitting time, the card, its memory by kind, processor cores, and what is left to commit |
| `VICTORY_AB=<seconds>,<switch>,...` | Flips the named switches within one run and reports each phase (diagnostics builds) |
| `VICTORY_MAP_CENSUS=1` | The title's page-mapping calls by who asked for them, and whether the views they make are ever touched |
| `VICTORY_FAULT_SAMPLE_MS=5` | Paging per frame, and which threads stand on kernel locks |
| `VICTORY_CULL_PROBE=1` | The card's side of the title's culling and of the draws that follow it |
| `VICTORY_NEUTRAL=<rrggbbaa>` | The stand-in texture in a colour of its own, to tell a waiting texture from a dark one |
| `VICTORY_INPLACE_POOL=1` | An experiment: the title's physical pages as sections the card opens, so buffers are placed on them with no copy |
| `--console series-s` | The Series S profile: 1080p output, a softer picture |
| `VICTORY_OUTPUT=1920x1080` | The title renders to that output size itself (Series X profile) |
| `VICTORY_FRAME_INTERVAL_MS=16.667` | Lets the title go above 30 fps (menus and videos reach 60; the game's clock stays right) |

## How to run it

You need Windows 10/11 x64, a CPU with AVX2, a Direct3D 12 GPU with shader
model 6.6 and mesh shaders, Rust (the toolchain is pinned), the MSVC build
tools, and your own dump of the title.

```powershell
git clone https://github.com/MTrv0/VIctory-AMD-UM
cd VIctory-AMD-UM
copy victory.example.toml victory.toml      # then set your paths, outside this folder
cargo build --locked --profile diag -p victory --features diagnostics
scripts\play.ps1 -Exe <path of your copy's executable>
```

Build with `--features diagnostics`: without it the memory lines and most of
the switches in the table above are not in the executable. The layer logs to
the console; to keep a run, add `*>&1 | Tee-Object target\<name>.log`.

`scripts\play.ps1 -Safe` leaves out the newest, faster ways; try it first when
something is wrong. `-RayTracing` turns the title's ray-traced indirect light on.

For PC FSR 4.1.2, set `[paths].fidelityfx_dir` in `victory.toml` or
`VICTORY_FIDELITYFX_DIR` to the folder containing AMD's signed
`amd_fidelityfx_upscaler_dx12.dll`. Use the DirectX 12 upscaler in
`Kits/FidelityFX/signedbin`. [AMD FSR SDK 2.4.0](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/tree/v2.4.0/Kits/FidelityFX/signedbin)

`scripts\play.ps1 -Exe <path> -Fsr4K quality` selects 2560×1440 input for
the retail 1.0.2.1 Series X 4K SDR profile. `balanced` selects 2258×1270
and `performance` selects 1920×1080. All three output 3840×2160. With
`victory run` directly, set `VICTORY_FSR_4K` to the preset name.
The log reports the provider at context creation and the actual input and
output sizes at the first successful temporal dispatch. The title profile
and PC FidelityFX bridge were ported from [DexNom/VIctory](https://github.com/DexNom/VIctory/commit/ab34a8b21477c94da2a6cf07249138e8bc84602e).

On a hybrid-graphics PC, the runtime and offline pipeline checks prefer a
high-performance adapter with Shader Model 6.6. The runtime logs its adapter
name, PCI vendor and device IDs, and dedicated VRAM. Set
`VICTORY_D3D12_ADAPTER` to a zero-based DXGI index or part of the adapter's
name to select it explicitly. With the launcher, pass
`-More @{VICTORY_D3D12_ADAPTER='NVIDIA'}`.

Before the first run, ahead of time (both can be stopped and go on later):

```powershell
target\diag\victory.exe shaders <the shader archives>   # every shader translated, minutes
target\diag\victory.exe warm --used                     # pipelines earlier runs drew with, for a new driver or build
```

Commands, debugging switches and upstream's own description:
[docs/README-fxceless.md](docs/README-fxceless.md). Every `VICTORY_...` switch is
described in a comment where it is read.

## What is different here

Against the fork this started from: the fixes and the settings under "Where it
stands", the diagnostics in the switch table, and pull requests of the upstream
project merged as they came. What that fork itself adds to VIctory, in short
(the reasons and the measurements, from its own PC, are in
[docs/findings.md](docs/findings.md)):

- **List calls are written down, not carried out, on the title's threads**
  (`VICTORY_THIN`): eight threads of ours translate them.
- **Submissions are prepared by a thread of ours and joined**
  (`VICTORY_ASYNC_SUBMIT`, `VICTORY_JOIN_PARTS`), with what can be spread over
  threads spread: refreshes, compares (AVX2), descriptor records, landings.
- **What shaders wrote comes back beside the write guards**, by the dwords that
  changed, on a thread of its own (`VICTORY_RELAY`, `VICTORY_LAND`).
- **Buffer fills that need bytes still on the card are done on the card**
  (`VICTORY_CARD_STEPS`) instead of waiting for it.
- **The title's writes are caught more cheaply**: one view opened at a fault,
  blocks that rest, places in the title's code that look before they write.
- **Textures go up on a copy queue of their own** and a slot shows one only after
  its upload ran, which also ended a device loss that came every 15 minutes or so.
- **Boats float**: textures that shaders write and the title's CPU reads go back
  to title memory (from fxceless and Geckomacabre, on by default here).
- **Frame record and replay** with per-pass times and shader variants compared
  turn by turn ([docs/replay.md](docs/replay.md)).

## Credits

This is a tree of other people's work with more on top. This copy is published
without its history; the commits and their authors are in the projects named
here.

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors: the loader, the runtime services, the Direct3D 12 back end and
  the shader recompiler.
- **[avatarmanz/VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX)**: the fork
  this one started from: the renderer patches, the submitting thread, the
  texture queue and most of what is listed above.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**: the fork
  that one started from, and the people whose pull requests it carries.
- **[DexNom/VIctory](https://github.com/DexNom/VIctory)**: ray tracing fixes,
  cube gradients, sparse textures.
- **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**:
  the ambient light idea, pipeline workers, and work by romainhedouin.
- **[FQY55kai/ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY)**.
- **[myokex/victory-amd](https://github.com/myokex/victory-amd)**: the guard over
  every view of a page (with Spexivus, joroyt and tightfall), and Joshua Odom's
  reads into title memory.
- **Geckomacabre** and **cxy0072019-sketch**: the texture read-back.
- **[XCL](https://github.com/ivall/xcl)** (GPL-2.0-only) was read for how the same
  title behaves under another layer; no code of it is here.
- This fork's changes were made with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as VIctory. See [LICENSE](LICENSE); the one file that is not
covered is named in [docs/asset-policy.md](docs/asset-policy.md).
