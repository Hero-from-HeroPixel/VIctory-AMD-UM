# The runs that check a build with the game before it goes to main: one after another, each with
# its settings, what to do in it, and its log. Read the logs with scripts\check-runs.ps1.
#   scripts\test-runs.ps1 -Exe <path of your own copy's executable>            all runs, in order
#   scripts\test-runs.ps1 -Exe <path> -Run defaults,filephys                   only these
#   scripts\test-runs.ps1 -Exe <path> -Run next                                the runs that follow the first round
#   scripts\test-runs.ps1 -Exe <path> -Run corpus                              the runs that came of reading the Whiplash corpus
#   scripts\test-runs.ps1 -Exe <path> -Run fixes                               the runs for the fixes of the night of 2026-11-28
#   scripts\test-runs.ps1 -Exe <path> -Run mj                                  the runs for what was ported on 2026-11-29
#   scripts\test-runs.ps1 -List                                           what the runs are
# Before each run it says what to do and waits for Enter (s skips the run, q ends). Close the game
# by its window when the run's time is up; the script then asks what you saw (one line, kept
# beside the log) and goes on to the next run.
# -Out      where the logs go (target\runs)
# -NoAsk    no questions: each run starts at once and nothing is asked after it
# -Quiet    the console shows warnings, errors and the frame lines only (the log has every line)
# -Build    diag (the default, with the memory and A/B lines the checks read) or release
# Do not build or run tests while a run is going: on 32 GB the compiler takes the commit the
# title needs and the run ends ("The paging file is too small").
param(
    [string]$Exe,
    [string[]]$Run = @('all'),
    [switch]$List,
    [string]$Out,
    [switch]$Quiet,
    [switch]$NoAsk,
    [ValidateSet('diag', 'release')][string]$Build = 'diag',
    # (For trying the script itself: another script in play.ps1's place.)
    [string]$Play
)

# The runs. `Gate`: its checks must pass before the build goes to main (it is what everyone runs,
# with nothing set). The others each turn ONE new thing on: a fault in one of them is that
# switch's, and the switch stays off.
$runs = @(
    @{ Name = 'warmup'; Gate = $true; Minutes = 0
       More = @{ VICTORY_PIPELINE_LOWEST = '0'; VICTORY_PIPELINE_WORKERS = '12'; VICTORY_PIPELINE_SLOW = '0' }
       About = 'The first start of this build: every shader is translated again and every pipeline made anew.'
       Do = 'Load your save and stand still until the picture is whole and steady (the frame line''s "being made" is 0); it can take many minutes. Then walk for a minute and close the game. No frame time of this run counts.'
       Look = 'Does it start, load and show a whole picture.' }
    @{ Name = 'defaults'; Gate = $true; Minutes = 10
       More = @{}
       About = 'Nothing set: what goes to main. The translator fixes, the texture-barrier fix, the slot fixes and the new log lines are all in this run.'
       Do = 'The usual route: a minute standing where you load, then walking, then a drive past traffic; go to the sea or a shore once (the ocean''s read-back) and indoors once.'
       Look = 'Anything wrong that was right before: vehicles (paint, panels), textures black or wrong, flicker, the water, faces and clothes, the HUD.' }
    @{ Name = 'filephys'; Minutes = 10
       More = @{ VICTORY_FILE_PHYSICAL = '1' }
       About = 'The title''s physical memory in temporary files instead of the page file (about 6 GB off the commit limit). Needs about 7 GB free in %TEMP%.'
       Do = 'The usual route, as in "defaults".'
       Look = 'Hitches or long stalls (the disk is written), textures arriving late, anything black.' }
    @{ Name = 'blocks'; Minutes = 10
       More = @{ VICTORY_TEXTURE_BLOCK_MB = '8'; VICTORY_TEXTURE_PLACE = 'fullest' }
       About = 'Texture blocks of 8 MiB that drain. This died 9 s after the start before the barrier fix.'
       Do = 'The usual route with a drive: streaming is what fills and empties blocks.'
       Look = 'Does it start at all; textures black for a frame; a crash.' }
    @{ Name = 'bvhmiss'; Minutes = 5
       More = @{ VICTORY_BVH_MISS = '1' }
       About = 'With the ray-tracing builder off, rays miss instead of walking unbuilt memory. Some shaders are translated once more.'
       Do = 'Go where plants looked purple or shade had bluish blotches; then one dim room.'
       Look = 'Plants and shade: green and even, or as before? Dim rooms: darker than before?' }
    @{ Name = 'sweep'; Minutes = 10
       More = @{ VICTORY_HOST_TEXTURE_SWEEP = '1'; VICTORY_POOL_STATS = '1' }
       About = 'Copies of textures whose title memory is no longer mapped are let go after a second; and the count of small textures.'
       Do = 'The usual route with a drive, and turn back the way you came once (textures needed again).'
       Look = 'Textures that come back late or black after turning back.' }
    @{ Name = 'slab'; Minutes = 5
       More = @{ VICTORY_DYNAMIC_SLAB = '128' }
       About = 'A list takes its descriptor slots 128 at a time.'
       Do = 'The usual route with the busiest place you know (most draws).'
       Look = 'Objects missing or flickering in busy scenes.' }
    @{ Name = 'chunk'; Minutes = 4
       More = @{ VICTORY_AB = '20,VICTORY_WIDE_CHUNK'; VICTORY_WIDE_CHUNK = '16' }
       About = 'A/B, 20 s phases: refreshes handed to the helper threads 16 at a time.'
       Do = 'STAND STILL outdoors in a busy place for the whole run, camera still. Do not move: the phases are compared.'
       Look = 'Flicker that comes and goes every 20 s.' }
    @{ Name = 'holdpages'; Minutes = 4
       More = @{ VICTORY_AB = '20,VICTORY_ASK_HOLD_PAGES'; VICTORY_CRITICAL_PATH = '1' }
       About = 'A/B, 20 s phases: the write watch''s askings hold only their pages.'
       Do = 'STAND STILL in the same place as in "chunk" for the whole run.'
       Look = 'Flicker or wrong geometry that comes and goes every 20 s.' }
    @{ Name = 'askfirst'; Minutes = 6
       More = @{ VICTORY_AB = '20,VICTORY_ASK_FIRST'; VICTORY_ASK_HOLD_PAGES = '1'; VICTORY_CRITICAL_PATH = '1' }
       About = 'A/B, 20 s phases: the asking begun early on a thread of its own.'
       Do = 'STAND STILL in the same place for 3 minutes, then walk the same short stretch back and forth for 3.'
       Look = 'Flicker, stale or wrong geometry in the on phases: if any, this switch is dropped.' }
    @{ Name = 'framegen'; Minutes = 3; FrameGen = $true
       More = @{ VICTORY_PANEL = '1' }
       About = 'Frame generation, as before, with the panel (F3): its badge says "X2 FG" while frames are generated.'
       Do = 'Walk and turn the camera; open the map or the phone once.'
       Look = 'The panel''s badge; the HUD and the panel sharp or smeared; anything new against the last -FrameGen run.' }
    @{ Name = 'kbm'; Minutes = 3
       More = @{ VICTORY_KBM_PC = '1' }
       About = 'Keyboard and mouse as the pad: W A S D, F2 or ~ locks the mouse for looking, Esc or P frees it; left button fire, right button aim.'
       Do = 'Unplug or leave the pad alone. Walk with the keys, lock the mouse and look around, open the pause menu and come back.'
       Look = 'Does looking work and stop when unlocked; does the cursor hide and come back.' }
    @{ Name = 'tearing'; Minutes = 2; Corpus = $true
       More = @{ VICTORY_ALLOW_TEARING = '1'; VICTORY_VSYNC = '0' }
       About = 'Presents that may tear (for displays with variable refresh).'
       Do = 'Walk and turn the camera; change between windowed and full screen once if you use that.'
       Look = 'A picture at all after the change of window; tearing is expected.' }
    # The two below are not part of "all": they look for a flicker of the whole picture. Every
    # frame is read back and compared with its neighbours (slower), and the pictures around a
    # frame that differs from both in a quarter of its blocks or more are saved.
    @{ Name = 'flicker'; Minutes = 8; Extra = $true
       More = @{ VICTORY_POP_WATCH = '60-900'; VICTORY_POP_MIN_BLIPS = '220'; VICTORY_POP_FOLDER = '{out}\flicker-pictures' }
       About = 'This build with nothing else set, every frame compared with its neighbours: catches the split-second flicker of the whole picture.'
       Do = 'Go where you saw the flicker and STAND STILL with the camera still (a moving camera hides it from the comparison). Stay several minutes; note the clock time when you see one.'
       Look = 'Each flicker you see: say how many and roughly when.' }
    @{ Name = 'flicker-main'; Minutes = 8; Extra = $true; Worktree = '.claude\worktrees\main-check'
       More = @{ VICTORY_POP_WATCH = '60-900'; VICTORY_POP_FOLDER = '{out}\flicker-main-pictures' }
       About = 'The same with the build of main from before this work (its own executable and its older shader cache): does main flicker too?'
       Do = 'The same place and the same standing still as in "flicker", as long.'
       Look = 'Each flicker you see: say how many and roughly when.' }
    # The runs after the first round (-Run next), for memory first: each builds on a trial that
    # passed. Compare their private bytes and "left to commit" with "defaults".
    @{ Name = 'small'; Minutes = 10; Extra = $true; Next = $true
       More = @{ VICTORY_POOL_SMALL = '1'; VICTORY_POOL_STATS = '1' }
       About = 'Small textures at multiples of 4 KiB in their blocks: by the count of the first round they hold 3.5 GB and would hold 0.9. Off since two lost devices on 2026-11-25; the likely cause was fixed since.'
       Do = 'The usual route with a drive: streaming makes and frees small textures. If the picture freezes and the game ends, that is the answer too.'
       Look = 'A crash or a freeze; small textures wrong (signs, decals, clothes, faces).' }
    @{ Name = 'sweepblocks'; Minutes = 10; Extra = $true; Next = $true
       More = @{ VICTORY_HOST_TEXTURE_SWEEP = '1'; VICTORY_TEXTURE_BLOCK_MB = '8'; VICTORY_TEXTURE_PLACE = 'fullest' }
       About = 'The two memory trials that passed, together: dead copies let go AND blocks small enough to empty, so that what is let go comes back as commit.'
       Do = 'The usual route with a drive, and turn back the way you came once.'
       Look = 'Textures late or black after turning back; a crash.' }
    @{ Name = 'lean'; Minutes = 15; Extra = $true; Next = $true
       More = @{ VICTORY_HOST_TEXTURE_SWEEP = '1'; VICTORY_TEXTURE_BLOCK_MB = '8'; VICTORY_TEXTURE_PLACE = 'fullest'; VICTORY_POOL_SMALL = '1'; VICTORY_POOL_STATS = '1'; VICTORY_BVH_MISS = '1' }
       About = 'Everything that passed, together, for longer: the candidate for the next defaults. Run it only if "small" and "sweepblocks" both went well.'
       Do = 'The usual route, 15 minutes, with a drive, the shore and a room.'
       Look = 'Anything wrong at all: this is what would become the default.' }
    @{ Name = 'vsync'; Minutes = 5; Extra = $true; Next = $true
       More = @{ VICTORY_VSYNC = '1' }
       About = 'Every present waits for the display''s refresh: does the split-second flicker of the whole picture go away? (It is in main too, and not in the frames we render.)'
       Do = 'Stand where you saw the flicker, camera still, as in the "flicker" run.'
       Look = 'Flickers: fewer, none, or as before. Also say what the display is and whether FreeSync / variable refresh is on.' }
    # The runs that came of reading the Whiplash corpus on 2026-11-28 (-Run corpus): no build is
    # needed for them, each sets one thing. Compare with "lean" (the defaults of today).
    @{ Name = 'burylag'; Minutes = 20; Extra = $true; Corpus = $true
       More = @{ VICTORY_BURY_LAG = '16' }
       About = 'NOW A DEFAULT of play.ps1 (2026-11-28), so this run is "defaults" by another name. Host lists are reset 16 landed submissions after their own, not 64: fewer alive, and their command memory (blocks of 32 MB, 5.4 GB in "lean") with them. Another AMD tester: about 2 GB less. The lag was put in against lost devices.'
       Do = 'The usual route for 20 minutes, with a drive, the shore and a room: as "lean".'
       Look = 'A freeze and the game ending (a lost device): that is the answer too. Anything drawn wrong that was right.' }
    @{ Name = 'portrt'; Minutes = 5; Extra = $true; Corpus = $true; RayTracing = $true
       More = @{ VICTORY_AB = '20,VICTORY_PORT_RT'; VICTORY_RT_STAMPS = '1' }
       About = 'With -RayTracing. A/B, 20 s phases: the wait of the submitting thread for one small fill of upload memory (21-31 ms every second frame on another RX 9070 XT) taken away. Shaders may be translated once more at the start.'
       Do = 'Wait until the picture is whole, then STAND STILL outdoors with the camera still for the whole run: the phases are compared.'
       Look = 'Lighting that changes every 20 s, flicker, anything black in the on phases.' }
    @{ Name = 'samplers'; Minutes = 6; Extra = $true; Corpus = $true
       More = @{ VICTORY_LIBRARY_STATIC_SAMPLERS = '0' }
       About = 'Pipelines whose programs read fixed samplers are made anew at each start, not taken from the library of an earlier one (on an NVIDIA card those read the wrong samplers: recoloured plants). The start takes longer: wait for the picture.'
       Do = 'Wait until the picture is whole (the frame line''s "being made" is 0). Then go where faces at a middle distance looked green or wrong, and to plants that had odd colours.'
       Look = 'Faces at a middle distance and plants: right now, or as before?' }
    @{ Name = 'pipewait'; Minutes = 8; Extra = $true; Corpus = $true
       More = @{ VICTORY_PIPELINE_WAIT_MS = '50' }
       About = 'A frame waits at most 50 ms for pipelines being made, not 500: three of the long frames of earlier runs were one such wait each.'
       Do = 'The usual route with a drive into parts of the map you have not been in today (new pipelines).'
       Look = 'Hitches: fewer or as before. Objects missing for a moment where they were not (their pipeline was not waited for).' }
    # The runs for the fixes of the night of 2026-11-28 (-Run fixes), in this order: the first is
    # this build's first start (every shader translated again: the translator's version is 5).
    @{ Name = 'fixes'; Minutes = 0; Extra = $true; Fixes = $true
       More = @{ VICTORY_PIPELINE_LOWEST = '0'; VICTORY_PIPELINE_WORKERS = '12'; VICTORY_PIPELINE_SLOW = '0' }
       About = 'The first start with the fixes: every shader is translated again and every pipeline made anew. The translator fixes and the face formula pass''s integer pipeline are on with nothing set.'
       Do = 'Load your save and stand still until the picture is whole (the frame line''s "being made" is 0); it can take many minutes. Then go to people: look at faces close, at a middle distance and far, and stay there a minute (remember the place: the next run goes back to it). Then a short walk and a drive past traffic. LAST: open the pause menu and close it again, twice (another tester''s game ends there), then close the game. No frame time of this run counts.'
       Look = 'Faces at a middle distance: right now, or green / wrong as before? Anything that was right and is wrong now (vehicles, plants, water, clothes, the HUD). Did the pause menu end the game?' }
    @{ Name = 'faces0'; Minutes = 4; Extra = $true; Fixes = $true
       More = @{ VICTORY_FORMULA_INTEGER = '0' }
       About = 'The face formula pass''s integer pipeline turned off: the same place as in "fixes", to see that a change of the faces is this fix''s and nothing else''s.'
       Do = 'Go to the same people at the same distances as in "fixes" and stay a minute; then close the game.'
       Look = 'Faces at a middle distance against the run before: the same, or worse here?' }
    @{ Name = 'quadguard'; Minutes = 6; Extra = $true; Fixes = $true
       More = @{ VICTORY_QUAD_GUARD = '1' }
       About = 'OFF unless set. Pixel programs that read a neighbouring pixel inside a branch take their own value where the neighbour is not running, in place of a stale one (5,587 of the title''s shaders have such reads). The pixel shaders are translated once more at the start: wait for the picture. Its price would show as shimmering or over-sharp texture at the edges of leaves and fences.'
       Do = 'Wait until the picture is whole. Then: the faces again; cars in the sun (paint, glass); bright lights and the sun through trees (bloom); plants, fences and hair close up.'
       Look = 'White or bright specks, faces, car paint: better, worse or the same as in "fixes"? Edges of leaves, fences and hair: shimmer or over-sharp?' }
    @{ Name = 'awake'; Minutes = 5; Extra = $true; Fixes = $true
       More = @{ VICTORY_CARD_AWAKE = 'turns' }
       About = 'play.ps1 keeps the card''s clocks up between submissions; here it is on for 20 s and off for 20 s in turns. On an NVIDIA card the frame rate was HIGHER with it off (19.0 against 17.4), and it was never measured here.'
       Do = 'Wait until the picture is whole, then STAND STILL outdoors with the camera still for the whole run: the turns are compared.'
       Look = 'Does the picture run smoother or rougher every 20 s?' }
    @{ Name = 'rtanswer'; Minutes = 6; Extra = $true; Fixes = $true; RayTracing = $true
       More = @{ VICTORY_BVH_TRACE = '1' }
       About = 'With -RayTracing: the two ray-tracing fixes are on (a structure''s compacted size answered at once, so that a structure is not copied over its neighbours; structure views in heap memory give their address). The ray-tracing shaders are translated again at the start.'
       Do = 'Wait until the picture is whole. A minute standing outdoors, then walk into a lit interior and out again, then a short drive. The same route in the next two runs.'
       Look = 'White specks: fewer, none, or as before? Lighting indoors. How it runs against ray tracing before.' }
    @{ Name = 'rtanswer0'; Minutes = 6; Extra = $true; Fixes = $true; RayTracing = $true
       More = @{ VICTORY_BVH_TRACE = '1'; VICTORY_BVH_SIZE_ANSWER = '0' }
       About = 'With -RayTracing and the size answer turned OFF: the comparison for "rtanswer" (the structure views'' fix stays on).'
       Do = 'The same route as in "rtanswer".'
       Look = 'White specks and the lighting against the run before: more here?' }
    @{ Name = 'rtfaults'; Minutes = 6; Extra = $true; Fixes = $true; RayTracing = $true
       More = @{ VICTORY_BVH_TRACE = '1'; VICTORY_BVH_FAULTS_ALL = '8192' }
       About = 'With -RayTracing: four times as many pages may be brought in for the ray walkers (the 2,048 allowed were all taken in 32 of 34 samples of the last ray-tracing run, and 120-131 pages a frame had no copy).'
       Do = 'The same route as in "rtanswer".'
       Look = 'White specks against "rtanswer". Does the game stall or end (memory)?' }
    # The runs for what was ported from another fork on 2026-11-28, midnight (-Run gray). Everything
    # ported that changes behaviour is OFF unless set; the first run sets nothing but the new lines.
    @{ Name = 'graybase'; Minutes = 6; Extra = $true; Gray = $true
       More = @{ VICTORY_THREAD_CPU = '1' }
       About = 'Nothing new turned on: the new lines only (where the submitting thread stands, its preparing split further, a line for every frame of 100 ms or more, our buffers alive by kind). The baseline for the runs after it.'
       Do = 'A minute standing where you load, then the usual walk and a drive past traffic. Remember the route: "cardkb", "cast" and "flipup" take it again.'
       Look = 'Anything wrong that was right before (nothing should differ from the last build).' }
    @{ Name = 'cuts'; Minutes = 8; Extra = $true; Gray = $true
       More = @{ VICTORY_AB = '20,VICTORY_KNOWN_FIRST,VICTORY_RETIRE_ONCE,VICTORY_RESET_ASIDE' }
       About = 'Three small cuts to the submitting thread''s own work, each on and off in turns of 20 s (eight combinations, 160 s a round): refreshes known to copy nothing set aside first, a repeated retire let go at once, list resets left to the helper thread.'
       Do = 'Wait until the picture is whole, then STAND STILL in a busy place (traffic and people in view) with the camera still for the whole run: the turns are compared.'
       Look = 'Anything flashing, missing or black as the turns change every 20 s.' }
    @{ Name = 'cutsall'; Minutes = 8; Extra = $true; Gray = $true
       More = @{ VICTORY_KNOWN_FIRST = '1'; VICTORY_RETIRE_ONCE = '1'; VICTORY_RESET_ASIDE = '1'; VICTORY_PRESIZE = '1'; VICTORY_CARD_DIRTY_LIST = '1' }
       About = 'All five cuts on for the whole run: does the picture stay right and the game hold while moving.'
       Do = 'The usual route with a drive, the sea or a shore once and indoors once.'
       Look = 'Anything wrong that was right in "graybase": objects stale or frozen in place, textures wrong, a crash.' }
    @{ Name = 'cardkb'; Minutes = 6; Extra = $true; Gray = $true
       More = @{ VICTORY_CARD_BUFFERS_MIN_KB = '64' }
       About = 'The title''s buffers from 64 KiB up keep their copy in the card''s memory (now: from 2 MiB), so the submitting thread no longer snapshots and compares 42-44 MB a frame of them (about 3 ms). Its price is card memory, which counts as commit: watch "left to commit".'
       Do = 'The same route as "graybase".'
       Look = 'Textures arriving late or black (the card fuller), stalls, the game ending (memory).' }
    @{ Name = 'cast'; Minutes = 6; Extra = $true; Gray = $true
       More = @{ VICTORY_ALIAS_CAST = '1' }
       About = 'The title''s packed light (written as whole numbers, read as colours) is read in place through a format cast, not copied into a buffer and a second texture at every change: about 0.3-0.5 GB less card memory by estimate. A test on this card showed the cast gives the right values.'
       Do = 'The same route as "graybase"; look at the sky, at light bouncing indoors and at shaded sides of buildings and cars.'
       Look = 'The sky, ambient and bounced light, reflections: the same as in "graybase"? Anything black, rainbow-coloured or blocky.' }
    @{ Name = 'flipup'; Minutes = 6; Extra = $true; Gray = $true
       More = @{ VICTORY_FLIP_AFTER_UPLOAD = '1' }
       About = 'A texture slot keeps its old texture until the new one''s upload has run (at most 8 s), where it could show a copy nothing had been put in yet: textures black for a moment while streaming.'
       Do = 'The same route as "graybase", and drive fast through parts of the map you have not been in today (streaming).'
       Look = 'Textures black for a moment as they stream in: fewer than in "graybase"? Textures staying blurry or old for longer than before?' }
    @{ Name = 'thinmore'; Minutes = 5; Extra = $true; Gray = $true
       More = @{ VICTORY_AB = '20,VICTORY_THIN_MORE' }
       About = 'Ten threads translating the title''s draw lists in place of eight, on and off in turns of 20 s. The eight are 72-89 % busy and the submitting thread stands 5-12 ms a frame; whether it stands at lists is what "graybase" says.'
       Do = 'Wait until the picture is whole, then STAND STILL in a busy place with the camera still for the whole run.'
       Look = 'Does the picture run smoother or rougher every 20 s?' }
    @{ Name = 'pack'; Minutes = 5; Extra = $true; Gray = $true
       More = @{ VICTORY_BUDGET_PACK = '1' }
       About = 'Each list''s small indirect budget is a slot of a shared buffer, not a 64 KiB buffer of its own: up to about 95 MB less commit.'
       Do = 'The usual walk and a drive past traffic.'
       Look = 'Objects missing or flickering (props, plants, crowds: they are drawn by indirect draws).' }
    # The runs for what was ported from another line on 2026-11-29 (-Run mj). Two fixes aimed at
    # skin and tattoos are ON with nothing set (16-bit values through tables as whole numbers; a
    # texture copy cut to the level it goes into); the rest counts or is off unless set.
    @{ Name = 'mjwarm'; Minutes = 0; Extra = $true; Mj = $true
       More = @{ VICTORY_PIPELINE_LOWEST = '0'; VICTORY_PIPELINE_WORKERS = '12'; VICTORY_PIPELINE_SLOW = '0' }
       About = 'The first start of this build (translator version 7): every shader is translated again and every pipeline made anew.'
       Do = 'Load your save and stand still until the picture is whole and steady (the frame line''s "being made" is 0); it can take many minutes. Then close the game. Nothing of this run counts.'
       Look = 'Does it start, load and show a whole picture.' }
    @{ Name = 'mjbase'; Minutes = 8; Extra = $true; Mj = $true
       More = @{}
       About = 'Nothing set: the two fixes for skin and tattoos are on, and the new lines count (copies cut to their level, slots whose swap was lost, bakes that sampled what was not on the card, which of the resolve''s two views is depth, the refreshes'' own work and standing).'
       Do = 'Go to people: several faces close up, bare arms and tattoos, a crowd. Then a minute standing in a busy place. Remember the route: "halves0", "clip0" and "keptsweep" take it again.'
       Look = 'Skin, tattoos and faces: wrong on anyone? Note the time on the clock when you see one. Anything else that was right before and is wrong now.' }
    @{ Name = 'halves0'; Minutes = 6; Extra = $true; Mj = $true
       More = @{ VICTORY_HALF_VIEWS = '0' }
       About = 'The comparison for "mjbase": 16-bit values through tables as before (the one face program''s own fix stays). Its first start translates the shaders again (a cache of its own): wait for "being made" 0 before judging.'
       Do = 'The same people and places as "mjbase".'
       Look = 'Skin, tattoos and faces against "mjbase": worse here, the same, or better?' }
    @{ Name = 'clip0'; Minutes = 6; Extra = $true; Mj = $true
       More = @{ VICTORY_COPY_CLIP = '0' }
       About = 'The comparison for "mjbase": texture copies larger than the level they go into are passed whole as before (they are still counted).'
       Do = 'The same people and places as "mjbase".'
       Look = 'Skin and tattoos against "mjbase": worse here, the same, or better?' }
    @{ Name = 'keptsweep'; Minutes = 6; Extra = $true; Mj = $true
       More = @{ VICTORY_KEPT_SWEEP = '120' }
       About = 'A texture slot left showing another texture after its swap was lost is made again from its own after 120 frames (with nothing set such slots are only counted). Worth it only if "mjbase" counted lost swaps.'
       Do = 'The same people and places as "mjbase", and a drive (streaming).'
       Look = 'Wrong textures on skin, arms or objects that stay wrong: fewer than in "mjbase"? Any texture flashing to another one.' }
    @{ Name = 'beside'; Minutes = 8; Extra = $true; Mj = $true
       More = @{ VICTORY_AB = '20,VICTORY_STORE_BESIDE,VICTORY_COPY_BESIDE' }
       About = 'The title''s writes into guarded memory are done through our own view without opening the block (no protection change, no wait for the guards'' lock), on and off in turns of 20 s (four combinations). The switches were in the tree and never run.'
       Do = 'Wait until the picture is whole, then STAND STILL in a busy place (traffic and people in view) with the camera still for the whole run: the turns are compared.'
       Look = 'Anything flashing, stale, frozen or black as the turns change every 20 s; a crash.' }
    @{ Name = 'noreset'; Minutes = 5; Extra = $true; Mj = $true
       More = @{ VICTORY_AB = '20,VICTORY_ASK_NORESET' }
       About = 'An asking of the write watch resets only the pages it found written, on and off in turns of 20 s (the askings are about 5 ms of the submitting thread''s frame).'
       Do = 'Wait until the picture is whole, then STAND STILL in a busy place with the camera still for the whole run.'
       Look = 'Anything stale or frozen (an object that stops moving, a texture that does not update) every 20 s.' }
    @{ Name = 'ports67'; Minutes = 8; Extra = $true; Mj = $true
       More = @{ VICTORY_AB = '20,VICTORY_PORT_GUARD,VICTORY_PORT_JOURNAL' }
       About = 'Renderer ports 6 and 7 together, on and off in turns of 20 s (four combinations): each was measured alone with no gain, never both in the world. They bear on the refreshes ahead of writes (12 ms) and the wait for the heaps'' records (3.7 ms).'
       Do = 'Wait until the picture is whole, then STAND STILL in a busy place with the camera still for the whole run.'
       Look = 'Anything flashing, stale or black as the turns change every 20 s; a crash.' }
    @{ Name = 'truedepth'; Minutes = 5; Extra = $true; Mj = $true
       More = @{ VICTORY_AB = '20,VICTORY_AMBIENT_TRUE_DEPTH' }
       About = 'The stand-in for bounced light reads the scene''s depth from the resolve''s other view, on and off in turns of 20 s. CHANGES THE PICTURE (no ray tracing): only worth it if "mjbase" says the view read today is a stencil plane.'
       Do = 'Stand indoors in a lit room with corners, furniture and a person in view, camera still; then the same outdoors in shade.'
       Look = 'Every 20 s: do creases and corners get shading, do walls and skin look less banded, or does the light go wrong or switch off?' }
    @{ Name = 'rtstamps'; Minutes = 8; Extra = $true; Mj = $true; RayTracing = $true
       More = @{ VICTORY_RT_STAMPS = '1'; VICTORY_BVH_TRACE = '1' }
       About = 'With -RayTracing: the card''s time by pass (builder, walks, the rest, the twelve longest pipelines), now that the size answer is on; and whether placed pages keep their number (on with nothing set).'
       Do = 'A minute standing where you load, then the usual walk; stay the whole 8 minutes (does one pass grow over the run?).'
       Look = 'White specks, dark patches, the lighting indoors. Does it get slower over the run?' }
    @{ Name = 'rtband'; Minutes = 5; Extra = $true; Mj = $true; RayTracing = $true
       More = @{ VICTORY_AMBIENT_RT = '0.7,8' }
       About = 'With -RayTracing: the ceiling on the title''s traced light is lifted (0.7,8 for 0.7,1.5); the floor that covers black holes stays.'
       Do = 'A cutscene or an interior you know to be darker with ray tracing than without, and the same walk as "rtstamps".'
       Look = 'Cutscenes and rooms: as bright as without ray tracing now? Anything blown out or with white specks.' }
)

if ($List) {
    foreach ($r in $runs) {
        $set = if ($r.More.Count) { ($r.More.Keys | Sort-Object | ForEach-Object { "$_=$($r.More[$_])" }) -join ' ' } else { '(nothing set)' }
        $kind = if ($r.Gate) { 'GATE ' } elseif ($r.Next) { 'next ' } elseif ($r.Extra) { 'extra' } else { 'trial' }
        $time = if ($r.Minutes) { "$($r.Minutes) min" } else { 'as long as it takes' }
        $flag = if ($r.FrameGen) { ' -FrameGen' } elseif ($r.RayTracing) { ' -RayTracing' } else { '' }
        "{0,-10} {1}  {2,-19} {3}{4}" -f $r.Name, $kind, $time, $set, $flag
        "           $($r.About)"
    }
    return
}
if (-not $Exe) { Write-Host 'Give the title''s executable: -Exe <path>. -List shows the runs.'; exit 1 }
if (-not (Test-Path $Exe)) { Write-Host "No $Exe."; exit 1 }
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $Play) { $Play = Join-Path $PSScriptRoot 'play.ps1' }
if (-not $Out) { $Out = Join-Path $root 'target\runs' }
New-Item -ItemType Directory -Force $Out | Out-Null
$names = $runs | ForEach-Object { $_.Name }
$wanted = if ($Run -contains 'all') { $runs | Where-Object { -not $_.Extra } | ForEach-Object { $_.Name } }
    elseif ($Run -contains 'next') { $runs | Where-Object { $_.Next } | ForEach-Object { $_.Name } }
    elseif ($Run -contains 'corpus') { $runs | Where-Object { $_.Corpus } | ForEach-Object { $_.Name } }
    elseif ($Run -contains 'fixes') { $runs | Where-Object { $_.Fixes } | ForEach-Object { $_.Name } }
    elseif ($Run -contains 'gray') { $runs | Where-Object { $_.Gray } | ForEach-Object { $_.Name } }
    elseif ($Run -contains 'mj') { $runs | Where-Object { $_.Mj } | ForEach-Object { $_.Name } }
    else { $Run }
$unknown = $wanted | Where-Object { $_ -notin $names }
if ($unknown) { Write-Host "No run named $($unknown -join ', '). The runs: $($names -join ', ')."; exit 1 }

# What is run: the commit, what is changed on top of it, and the executable's time.
$commit = (& git -C $root rev-parse --short HEAD 2>$null)
$branch = (& git -C $root rev-parse --abbrev-ref HEAD 2>$null)
$changed = @(& git -C $root status --porcelain 2>$null).Count
$victory = Join-Path $root "target\$Build\victory.exe"
$built = if (Test-Path $victory) { (Get-Item $victory).LastWriteTime.ToString('yyyy-MM-dd HH:mm') } else { 'missing' }
$colour = [regex]'\x1b\[[0-9;]*m'
$shown = [regex]' (WARN|ERROR) |fps, [\d.]+ ms/frame|frame times:|A/B phase|host GPU'

foreach ($r in $runs | Where-Object { $_.Name -in $wanted }) {
    $busy = @(Get-Process cargo, rustc -ErrorAction SilentlyContinue)
    Write-Host ''
    Write-Host ("=== {0} ({1}) ===" -f $r.Name, $(if ($r.Gate) { 'gate' } else { 'trial' })) -ForegroundColor Cyan
    Write-Host $r.About
    $set = if ($r.More.Count) { ($r.More.Keys | Sort-Object | ForEach-Object { "$_=$($r.More[$_])" }) -join ' ' } else { '(nothing set)' }
    Write-Host "Settings: $set$(if ($r.FrameGen) { ' -FrameGen' })$(if ($r.RayTracing) { ' -RayTracing' })"
    Write-Host "Do:       $($r.Do)"
    Write-Host "Look at:  $($r.Look)"
    Write-Host ("Time:     {0}" -f $(if ($r.Minutes) { "about $($r.Minutes) minutes, then close the game by its window" } else { 'as long as it takes, then close the game by its window' }))
    if ($busy) { Write-Host 'A build is running (cargo or rustc): wait for it to end, it takes the memory the title needs.' -ForegroundColor Yellow }
    $answer = if ($NoAsk) { '' } else { Read-Host 'Enter to start, s to skip this run, q to stop here' }
    if ($answer -eq 'q') { break }
    if ($answer -eq 's') { continue }

    $log = Join-Path $Out "$($r.Name).log"
    $writer = New-Object System.IO.StreamWriter($log, $false, (New-Object System.Text.UTF8Encoding($false)))
    $began = Get-Date
    $writer.WriteLine("# run $($r.Name); settings: $set$(if ($r.FrameGen) { ' -FrameGen' })$(if ($r.RayTracing) { ' -RayTracing' }); build $Build of $built; branch $branch at $commit with $changed files changed; started $($began.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ'))")
    # (`{out}` in a setting: the folder of the logs. A folder named there is made.)
    $more = @{}
    foreach ($k in $r.More.Keys) { $more[$k] = $r.More[$k].Replace('{out}', $Out) }
    if ($more.VICTORY_POP_FOLDER) { New-Item -ItemType Directory -Force $more.VICTORY_POP_FOLDER | Out-Null }
    $switches = @{ Exe = $Exe; More = $more; Build = $Build }
    # A run of another build: that worktree's own play.ps1 and executable.
    $play = $Play
    if ($r.Worktree) {
        $play = Join-Path $root (Join-Path $r.Worktree 'scripts\play.ps1')
        if (-not (Test-Path (Join-Path $root (Join-Path $r.Worktree "target\$Build\victory.exe")))) {
            $writer.Close(); Write-Host "No build in $($r.Worktree): this run is left out." -ForegroundColor Yellow; continue
        }
    }
    if ($r.FrameGen) { $switches.FrameGen = $true }
    if ($r.RayTracing) { $switches.RayTracing = $true }
    try {
        # Every line of the layer as it wrote it: one record a line, without the console's wrapping
        # and colour codes (what `Tee-Object` kept), in UTF-8.
        & $play @switches *>&1 | ForEach-Object {
            $line = $colour.Replace("$_", '')
            $writer.WriteLine($line)
            if (-not $Quiet -or $shown.IsMatch($line)) { $line }
        }
    } finally {
        $took = (Get-Date) - $began
        $writer.WriteLine("# run $($r.Name) ended after $([int]$took.TotalSeconds) s")
        $writer.Close()
    }
    Write-Host ("The run took {0:0.0} minutes; its log: {1}" -f $took.TotalMinutes, $log)
    if ($NoAsk) { continue }
    $note = Read-Host 'What did you see? (one line; with the time by the clock if something was wrong; Enter for nothing wrong)'
    if (-not $note) { $note = 'nothing wrong seen' }
    Set-Content -Path (Join-Path $Out "$($r.Name).notes.txt") -Value $note -Encoding utf8
}
Write-Host ''
$where = if ($Out -ne (Join-Path $root 'target\runs')) { ' -Dir "' + $Out + '"' } else { '' }
Write-Host ('Done. Read the runs with: scripts\check-runs.ps1' + $where)
