# Starts the title with the settings this fork is played with (README.md, "How to run it").
#   scripts\play.ps1 -Exe <path of your own copy's executable>
# -Safe         without the newer, faster ways (the first thing to try when something is wrong)
# -RayTracing   the title's own ray-traced indirect light: lit interiors, about a third slower
# -Fsr4K        PC FidelityFX 4.1.2 at 3840x2160 (native, ultra, quality, balanced or performance)
# -FrameGen     AMD FidelityFX frame generation on the host's upscaled frames (FSR 4K quality
#               unless -Fsr4K names another, and without VICTORY_THIN)
# -Build        target\diag (the default, the build all measurements are of) or target\release
# -More         other settings: -More @{VICTORY_PANEL='1'}
# Run it from a normal window, not as administrator: the driver then keeps its shader cache elsewhere.
param(
    [Parameter(Mandatory)][string]$Exe,
    [switch]$Safe,
    [switch]$RayTracing,
    [ValidateSet('native', 'ultra', 'quality', 'balanced', 'performance')][string]$Fsr4K,
    [switch]$FrameGen,
    [ValidateSet('diag', 'release')][string]$Build = 'diag',
    [hashtable]$More = @{}
)
$settings = @{
    VICTORY_TEXTURE_NO_WAIT = '1'; VICTORY_RELAY = '2'; VICTORY_WIDE_BACK = '1'; VICTORY_CARD_REHASH_RUNS = '1'
    VICTORY_JOIN_COPIES = '1'; VICTORY_INDIRECT_WINDOW = '1'; VICTORY_RELAY_COPY = '1'; VICTORY_CARD_STEPS = '2'
    VICTORY_INDIRECT_BATCH = '2'; VICTORY_MAP_THREADS = '1'; VICTORY_TITLE_PRIORITIES = '0'; VICTORY_CARD_AWAKE = '1'
    VICTORY_SHOW_AFTER = '1'; VICTORY_AMBIENT = '0.8'; VICTORY_D3D12_DRED = 'light'
}
if ($Safe) {
    $settings.VICTORY_UNDER_WIDE = '0'; $settings.VICTORY_LAND_ECHO = '0'
} else {
    $settings.VICTORY_THIN = '1'; $settings.VICTORY_JOIN_PARTS = '8'; $settings.VICTORY_UPLOAD_AHEAD = '1'
    # Measured on an RX 9070 XT, 32 GB (2026-11-26): 70-73 ms a frame without these, 54 with.
    # The title's 185 MB graphics heap in place, without the clamp of each indirect draw alone
    # (45 ms a frame here; not needed since the raw twins fix), and the compares of buffers
    # from 2 MiB on the card. To go back: -More @{VICTORY_PORT_CONSTANTS='0'; VICTORY_CARD_BUFFERS_MIN_MB='4'}
    $settings.VICTORY_PORT_CONSTANTS = '1'; $settings.VICTORY_PORT_CONSTANTS_ORDER = '0'
    $settings.VICTORY_CARD_BUFFERS_MIN_MB = '2'
    # Measured 2026-11-27 (ab-ports2, standing, 5,200 draws): 47.6 ms a frame without, 40.7 with.
    # What shaders write into copies of write-combined title memory of 1 MiB or more stays on the
    # card. To go back: -More @{VICTORY_WC_NO_BACK='0'}
    $settings.VICTORY_WC_NO_BACK = '1'
    # The title's physical memory in sections of 256 MB (2026-11-27; five runs, 132 samples after the
    # first minute in the world: none over 100 ms a frame, the longest 80.8; six runs without: six
    # over 100 ms, the longest 230.6). A Windows worker that rebuilds large pages walks every view of
    # a section for each page it moves, and the title's memory was one section of 6.1 GiB in about
    # 100,000 views. 256 or more: the 185 MB heap of port 1 must fit in one. To go back:
    # -More @{VICTORY_SECTION_MB='0'}
    $settings.VICTORY_SECTION_MB = '256'
    # Memory, measured 2026-11-28 (run "lean", 7 minutes; scripts\test-runs.ps1): private bytes at
    # most 26.6 GB where the run with none of these had 29.5, the textures' blocks 3.9 GB where
    # they were 6.4, no error and no lost device. Each also ran alone.
    # - Host copies of textures whose title memory is no longer mapped go after a second while
    #   the PC is short of memory (16,400 of them, 2.3 GB, in that run).
    # - Texture blocks of 8 MiB, new textures placed in the fullest: a block that empties is
    #   given back (80 were), where one of 64 MiB almost never empties.
    # - Small textures at multiples of 4 KiB in their block: 54,000 of them held 3.5 GB in
    #   pieces of 64 KiB and hold 0.9 GB so. This one was off since two lost devices on
    #   2026-11-25; 11 minutes in two runs without one since. If the card is lost
    #   ("host GPU device removed"), take it out first.
    # To go back: -More @{VICTORY_HOST_TEXTURE_SWEEP='0'; VICTORY_TEXTURE_BLOCK_MB='64';
    # VICTORY_TEXTURE_PLACE='first'; VICTORY_POOL_SMALL='0'}
    $settings.VICTORY_HOST_TEXTURE_SWEEP = '1'; $settings.VICTORY_TEXTURE_BLOCK_MB = '8'
    $settings.VICTORY_TEXTURE_PLACE = 'fullest'; $settings.VICTORY_POOL_SMALL = '1'
}
# Without the ray-tracing structure builder the title's rays walked structures that were never
# built, and the screen probes turned what they found into violet light: purple plants, bluish
# blotches in shade. Now such rays miss (seen 2026-11-28: "plants look good, rooms are good too").
# Not with -Safe, and it does nothing with -RayTracing. To go back: -More @{VICTORY_BVH_MISS='0'}
if (-not $RayTracing -and -not $Safe) { $settings.VICTORY_BVH_MISS = '1' }
if ($RayTracing) { $settings.VICTORY_BVH_BUILDER = '1'; $settings.VICTORY_AMBIENT_RT = '0.7,1.5' }
if ($Fsr4K) { $settings.VICTORY_FSR_4K = $Fsr4K.ToLowerInvariant() }
if ($FrameGen) {
    # Frame generation takes its depth and motion from the host's FSR upscale.
    $settings.VICTORY_FIDELITYFX_FRAMEGEN = '1'; $settings.VICTORY_THIN = '0'
    if (-not $Fsr4K) { $settings.VICTORY_FSR_4K = 'quality' }
}
foreach ($k in $More.Keys) { $settings[$k] = $More[$k] }

$victory = Join-Path $PSScriptRoot "..\target\$Build\victory.exe"
if (-not (Test-Path $victory)) { Write-Host "No $victory. Build it first (README.md)."; exit 1 }
if (-not (Test-Path $Exe)) { Write-Host "No $Exe."; exit 1 }
# (Other settings left over in this window go; where your files are stays.)
$paths = 'VICTORY_CONFIG', 'VICTORY_GAME_DIR', 'VICTORY_CACHE_DIR', 'VICTORY_DATA_DIR', 'VICTORY_FIDELITYFX_DIR'
$inherited = @(Get-ChildItem Env:VICTORY_* | Where-Object { $_.Name -notin $paths })
foreach ($entry in $inherited) { Remove-Item "Env:$($entry.Name)" }
foreach ($k in $settings.Keys) { Set-Item "Env:$k" $settings[$k] }
$discarded = $inherited | Where-Object {
    $_.Name -notin $More.Keys -and -not $_.Value.Equals([Environment]::GetEnvironmentVariable($_.Name))
} | Sort-Object Name
if ($discarded) {
    Write-Host "Discarded inherited values for $($discarded.Name -join ', '). Use -More to pass them explicitly."
}
$Exe = (Resolve-Path $Exe).Path
Push-Location (Join-Path $PSScriptRoot '..')   # victory.toml is looked for here
try { & $victory run $Exe --execute } finally { Pop-Location }
