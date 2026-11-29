# Reads the logs of scripts\test-runs.ps1 and says, run by run, whether it passed: errors, how it
# ended, the frame times and the memory in the open world, and what each run was made to show.
#   scripts\check-runs.ps1                         the logs in target\runs
#   scripts\check-runs.ps1 -Run defaults,filephys  only these
#   scripts\check-runs.ps1 -Files target\n2.log    any log of a run, old ones too (checked as a
#                                                  run named after the file)
# The verdicts: PASS, FAIL (an error, a lost device, a crash, or what the run must show is not
# there), LOOK (nothing failed, but something is to be read or compared by eye: it says what).
# The picture is not in a log: what you wrote after each run is printed with it.
# The summary is also written to <Dir>\summary.txt.
param(
    [string]$Dir,
    [string[]]$Run,
    [string[]]$Files
)
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $Dir) { $Dir = Join-Path $root 'target\runs' }

# What each run must show beside the common checks. `Must`: a line with this text is there.
# `Not`: none is. `Show`: the last line with this text is printed (cut), for reading.
$specific = @{
    warmup    = @{ Show = @('pipelines: ') }
    defaults  = @{ Show = @('have a newer target at their title memory') }
    filephys  = @{ Must = @('VICTORY_FILE_PHYSICAL=1: '); Not = @('no section of a file'); Show = @('VICTORY_FILE_PHYSICAL=1: ', 'renderer port 1') }
    blocks    = @{ Must = @('memory in blocks'); Show = @('memory in blocks') }
    sweep     = @{ Must = @('textures in blocks by their piece'); Show = @('no longer mapped, let go while the PC is short', 'textures in blocks by their piece') }
    askfirst  = @{ Show = @('asking begun when they had the lock') }
    framegen  = @{ Must = @('FidelityFX frame generation: generated frames'); Show = @('FidelityFX frame generation: presents since the last report') }
    kbm       = @{ Show = @('mouse look toggled') }
    tearing   = @{ Show = @('presenting to a window') }
    small     = @{ Must = @('textures in blocks by their piece'); Show = @('textures in blocks by their piece', 'memory in blocks') }
    sweepblocks = @{ Must = @('memory in blocks'); Show = @('no longer mapped, let go while the PC is short', 'memory in blocks') }
    lean      = @{ Must = @('memory in blocks', 'textures in blocks by their piece'); Show = @('no longer mapped, let go while the PC is short', 'textures in blocks by their piece', 'memory in blocks') }
    burylag   = @{ Must = @('host lists alive'); Show = @('host lists alive', ' of 32.00 MB write-combined', 'memory in blocks') }
    portrt    = @{ Must = @('renderer port RT'); Show = @('renderer port RT', 'waited for flights, per frame') }
    samplers  = @{ Show = @('pipelines: ') }
    pipewait  = @{ Must = @('host pipeline wait budget per frame millis=50'); Show = @('host pipeline wait budget per frame') }
    fixes     = @{ Must = @('the formula pass has its integer pipeline'); Not = @('shader does not translate'); Show = @('the formula pass has its integer pipeline', 'the face formula pass runs its', 'pipelines: ') }
    faces0    = @{ Not = @('the face formula pass runs its integer pipeline', 'shader does not translate'); Show = @('pipelines: ') }
    quadguard = @{ Must = @('VICTORY_QUAD_GUARD=1: quad reads'); Not = @('shader does not translate'); Show = @('VICTORY_QUAD_GUARD=1: quad reads', 'pipelines: ') }
    awake     = @{ Must = @('the card is kept awake, by turns'); Show = @('the card is kept awake, by turns') }
    rtanswer  = @{ Must = @('bvh trace summary'); Not = @('shader does not translate'); Show = @('bvh trace summary', 'pages that had no copy', 'faults in all', 'waited for flights, per frame') }
    rtanswer0 = @{ Must = @('bvh trace summary'); Show = @('bvh trace summary', 'pages that had no copy', 'faults in all', 'waited for flights, per frame') }
    rtfaults  = @{ Must = @('bvh trace summary'); Show = @('bvh trace summary', 'pages that had no copy', 'faults in all', 'waited for flights, per frame') }
    graybase  = @{ Must = @('the submitting thread''s frame: worked', 'memory by owner (MB)'); Show = @('the submitting thread''s frame: worked', 'translation behind the title''s submits', 'preparing split further per frame', 'memory by owner (MB)', 'slow frame (VICTORY_THREAD_CPU)') }
    cuts      = @{ Must = @('the submitting thread''s small cuts per frame'); Show = @('the submitting thread''s small cuts per frame', 'the submitting thread''s frame: worked') }
    cutsall   = @{ Must = @('the submitting thread''s small cuts per frame'); Show = @('the submitting thread''s small cuts per frame', 'the submitting thread''s frame: worked', 'host lists alive') }
    cardkb    = @{ Show = @('host copies in the card''s memory', 'preparing split further per frame', 'memory by owner (MB)') }
    cast      = @{ Must = @('read in place by a cast where the host can (VICTORY_ALIAS_CAST=1)'); Show = @('(VICTORY_ALIAS_CAST): ', 'read from that texture by a copy on the host', 'memory by owner (MB)') }
    flipup    = @{ Show = @('slots shown late that waited for their texture''s upload') }
    thinmore  = @{ Must = @('translation behind the title''s submits'); Show = @('translation behind the title''s submits', 'the submitting thread''s frame: worked') }
    pack      = @{ Show = @('host lists alive', 'memory by owner (MB)') }
    mjbase    = @{ Must = @('texture copies larger than their destination level, since the start', 'kept slots whose swap was lost'); Not = @('shader does not translate', 'runs its integer pipeline'); Show = @('programs move halves', 'the face formula pass needs no integer pipeline', 'as its unsigned twin', 'values the console converts', 'texture copies larger than their destination level, since the start', 'kept slots whose swap was lost', 'its swap was lost (VICTORY_KEPT_SWEEP)', 'a bake draw gets no texture pass', 'the pass ahead of a bake draw left due textures', 'the resolve''s views of depth (once)', 'the work spread over threads in them per frame') }
    halves0   = @{ Not = @('shader does not translate'); Show = @('the face formula pass runs its', 'texture copies larger than their destination level, since the start', 'pipelines: ') }
    clip0     = @{ Must = @('VICTORY_COPY_CLIP=0'); Show = @('texture copies larger than their destination level, since the start', 'kept slots whose swap was lost') }
    keptsweep = @{ Must = @('kept slots whose swap was lost'); Show = @('kept slots whose swap was lost', 'its swap was lost (VICTORY_KEPT_SWEEP)') }
    beside    = @{ Must = @('the title''s writes beside the guards, since the start'); Show = @('the title''s writes beside the guards, since the start', 'the submitting thread''s frame: worked', 'preparing split further per frame') }
    noreset   = @{ Show = @('the submitting thread''s frame: worked', 'preparing split further per frame') }
    ports67   = @{ Show = @('the submitting thread''s frame: worked', 'preparing split further per frame', 'the work spread over threads in them per frame') }
    truedepth = @{ Show = @('the resolve''s views of depth (once)') }
    rtstamps  = @{ Must = @('bvh trace summary'); Show = @('bvh trace summary', 'VICTORY_RT_STAMPS', 'waited for flights, per frame') }
    rtband    = @{ Show = @('bvh trace summary') }
}
# In no run.
$never = @(
    @{ Text = 'a host state prelude did not record'; Why = 'a list of ours did not close (the fault of the 8 MiB blocks)' }
    @{ Text = 'host GPU device removed'; Why = 'the card was lost' }
    @{ Text = 'host GPU failure'; Why = 'the layer ended the run on a failure of the card or of a list' }
    @{ Text = 'os error 1455'; Why = 'out of commit: the paging file is too small' }
    @{ Text = 'panicked at'; Why = 'a panic of ours' }
    @{ Text = 'could not be had again'; Why = 'a shader let go was not found again' }
)
# Counted and said, not a failure by itself.
$counted = @(
    @{ Text = 'no free dynamic descriptor slots'; Why = 'descriptor slots ran out: draws were dropped' }
    @{ Text = 'memory for the title could not be had'; Why = 'an allocation of the title was refused' }
    @{ Text = 'could not be tiled'; Why = 'a texture copied back was not tiled (the XOR fix should have ended this)' }
    @{ Text = 'pieces cut from blocks not ripe'; Why = '' }
)

function Get-Percentile([double[]]$values, [double]$q) {
    if (-not $values -or $values.Count -eq 0) { return $null }
    $sorted = $values | Sort-Object
    $sorted[[int][Math]::Round(($sorted.Count - 1) * $q)]
}
function Format-Cut([string]$text, [int]$most = 300) {
    $t = ($text -replace '\s{2,}', ' ')
    if ($t.Length -gt $most) { $t.Substring(0, $most) + ' ...' } else { $t }
}

$stamp = [regex]'^(?:victory\.exe : )?(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d)\.\d+Z\s+(TRACE|DEBUG|INFO|WARN|ERROR)\s+([\w:]+): (.*)$'
$colour = [regex]'\x1b\[[0-9;]*m'
$frameLine = [regex]'^([\d.]+) fps, ([\d.]+) ms/frame \(([\d.]+) preparing.*? (\d+) draws/frame, dropped (\d+) without a host pipeline \(([\d.]+) being made\)'
$cardBusy = [regex]'the card busy ([\d.]+) ms/frame'
$memoryLine = [regex]'^memory: (\d+) MB private .*? and (\d+) MB left to commit'
$spreadLine = [regex]'^frame times: (\d+) frames, median ([\d.]+) ms, p95 ([\d.]+), p99 ([\d.]+), longest ([\d.]+); (\d+) over 50 ms, (\d+) over 100 ms'
$popLine = [regex]'^pop watch: frame (\d+) at ([\d.]+) s: (\d+) blips'
$abLine = [regex]'^A/B phase (\d+) bits (\d+) on \[(.*?)\]: (\d+) frames, mean ([\d.]+) ms, median ([\d.]+), p90 ([\d.]+), (\d+) draws a frame'

function Read-Run([string]$path, [string]$name) {
    $r = @{
        Name = $name; Path = $path; Header = ''; Records = 0; Errors = New-Object System.Collections.Generic.List[string]
        Warns = @{}; Never = @{}; Counted = @{}; Has = @{}; Last = @{}
        Frames = New-Object System.Collections.Generic.List[object]; Memory = New-Object System.Collections.Generic.List[object]
        Spread = New-Object System.Collections.Generic.List[object]; AB = New-Object System.Collections.Generic.List[object]
        First = $null; End = $null; Ended = ''; BeingMade = $null
        Flickers = New-Object System.Collections.Generic.List[object]; Watched = ''
    }
    $texts = @()
    foreach ($s in $specific.Values) { foreach ($k in 'Must', 'Not', 'Show') { if ($s[$k]) { $texts += $s[$k] } } }
    $texts = $texts | Select-Object -Unique
    $handle = {
        param($time, $level, $target, $text)
        $r.Records++
        if (-not $r.First) { $r.First = $time }
        $r.End = $time
        if ($level -eq 'ERROR') { if ($r.Errors.Count -lt 5) { $r.Errors.Add("$time $(Format-Cut $text 260)") } else { $r.Errors.Add('') } }
        elseif ($level -eq 'WARN') {
            # A kind of warning: its text to the first number or 70 letters.
            $kind = ($text -replace '[0-9].*$', '')
            if ($kind.Length -gt 70) { $kind = $kind.Substring(0, 70) }
            $r.Warns[$kind] = 1 + [int]$r.Warns[$kind]
        }
        foreach ($n in $never) { if ($text.Contains($n.Text)) { $r.Never[$n.Text] = 1 + [int]$r.Never[$n.Text] } }
        foreach ($n in $counted) { if ($text.Contains($n.Text)) { $r.Counted[$n.Text] = 1 + [int]$r.Counted[$n.Text]; $r.Last[$n.Text] = $text } }
        foreach ($t in $texts) { if ($text.Contains($t)) { $r.Has[$t] = 1 + [int]$r.Has[$t]; $r.Last[$t] = $text } }
        if ($text.Contains(' fps, ')) {
            $m = $frameLine.Match($text)
            if ($m.Success) {
                $busy = $cardBusy.Match($text)
                $r.Frames.Add(@{ At = [datetime]$time; Ms = [double]$m.Groups[2].Value; Preparing = [double]$m.Groups[3].Value
                    Draws = [int]$m.Groups[4].Value; Dropped = [int]$m.Groups[5].Value; Card = $(if ($busy.Success) { [double]$busy.Groups[1].Value } else { $null }) })
                $r.BeingMade = [double]$m.Groups[6].Value
            }
        } elseif ($text.StartsWith('memory: ')) {
            $m = $memoryLine.Match($text)
            if ($m.Success) { $r.Memory.Add(@{ At = [datetime]$time; Private = [int]$m.Groups[1].Value; Left = [int]$m.Groups[2].Value }) }
        } elseif ($text.StartsWith('frame times: ')) {
            $m = $spreadLine.Match($text)
            if ($m.Success) {
                $r.Spread.Add(@{ At = [datetime]$time; Frames = [int]$m.Groups[1].Value; Median = [double]$m.Groups[2].Value; P99 = [double]$m.Groups[4].Value
                    Longest = [double]$m.Groups[5].Value; Over50 = [int]$m.Groups[6].Value; Over100 = [int]$m.Groups[7].Value })
            }
        } elseif ($text.StartsWith('A/B phase ')) {
            $m = $abLine.Match($text)
            if ($m.Success) {
                $r.AB.Add(@{ Phase = [int]$m.Groups[1].Value; On = $m.Groups[3].Value; Frames = [int]$m.Groups[4].Value; Median = [double]$m.Groups[6].Value
                    P90 = [double]$m.Groups[7].Value; Draws = [int]$m.Groups[8].Value })
            }
        } elseif ($text.StartsWith('pop watch')) {
            # (880 blocks a picture: 220 that differ from both neighbours is a quarter of it.)
            $m = $popLine.Match($text)
            if ($m.Success -and [int]$m.Groups[3].Value -ge 220) { $r.Flickers.Add(@{ Time = $time; Frame = [int]$m.Groups[1].Value; Blips = [int]$m.Groups[3].Value; Text = $text }) }
            elseif ($text.StartsWith('pop watch, since the start')) { $r.Watched = $text }
        } elseif ($text.Contains('title suspended; ending the title')) { $r.Ended = 'closed by its window' }
        elseif ($text.Contains('did not finish suspending')) { $r.Ended = 'closed by its window (the title was slow to suspend)' }
    }
    # A record starts at a time stamp; what follows without one belongs to it (a log taken with
    # Tee-Object is wrapped at the console's width, and a backtrace has lines of its own).
    $reader = New-Object System.IO.StreamReader($path, $true)
    $current = $null
    try {
        while ($null -ne ($line = $reader.ReadLine())) {
            if ($line.IndexOf([char]27) -ge 0) { $line = $colour.Replace($line, '') }
            if ($line.StartsWith('# run ')) { if (-not $r.Header) { $r.Header = $line.Substring(2) }; continue }
            if ($line.Length -gt 24 -and ($line[4] -eq '-' -or $line.StartsWith('victory.exe : '))) {
                $m = $stamp.Match($line)
                if ($m.Success) {
                    if ($current) { & $handle $current[0] $current[1] $current[2] $current[3] }
                    $current = @($m.Groups[1].Value, $m.Groups[2].Value, $m.Groups[3].Value, $m.Groups[4].Value)
                    continue
                }
            }
            if ($current) {
                if ($current[3].Length -lt 6000) { $current[3] += $line }
                # (What the layer writes without a stamp at its end: a failure's own line.)
                foreach ($n in $never) { if ($line.Contains($n.Text)) { $r.Never[$n.Text] = 1 + [int]$r.Never[$n.Text] } }
            }
        }
        if ($current) { & $handle $current[0] $current[1] $current[2] $current[3] }
    } finally { $reader.Close() }
    $r
}

function Write-Run($r, $defaults) {
    $out = New-Object System.Collections.Generic.List[string]
    $fail = New-Object System.Collections.Generic.List[string]
    $look = New-Object System.Collections.Generic.List[string]
    $out.Add("=== $($r.Name) ===")
    if ($r.Header) { $out.Add("  $($r.Header)") }
    if ($r.Records -eq 0) { $out.Add('  no line of the layer in this log'); return @{ Lines = $out; Verdict = 'FAIL'; Why = 'an empty log' } }
    $minutes = (([datetime]$r.End) - ([datetime]$r.First)).TotalMinutes
    $out.Add(("  {0:0.0} minutes ({1} to {2} UTC), {3} lines; {4}" -f $minutes, $r.First.Substring(11), $r.End.Substring(11), $r.Records, $(if ($r.Ended) { $r.Ended } else { 'NOT closed by its window: the log ends without the title suspending' })))
    if (-not $r.Ended) { $fail.Add('the run did not end by the window being closed (a crash, or the log was cut)') }

    # Errors and what must never be there.
    if ($r.Errors.Count) {
        $fail.Add("$($r.Errors.Count) ERROR lines")
        foreach ($e in ($r.Errors | Where-Object { $_ })) { $out.Add("  ERROR $e") }
    }
    foreach ($n in $never) { if ($r.Never[$n.Text]) { $fail.Add("$($n.Why) (`"$($n.Text)`", $($r.Never[$n.Text]) times)") } }
    foreach ($n in $counted) {
        if ($r.Counted[$n.Text]) {
            if ($n.Text -eq 'pieces cut from blocks not ripe') {
                if ($r.Last[$n.Text] -notmatch '(\D|^)0 pieces cut from blocks not ripe') { $look.Add('pieces were cut from blocks not ripe (must be 0): ' + (Format-Cut $r.Last[$n.Text] 200)) }
            } else { $look.Add("$($n.Why) (`"$($n.Text)`", $($r.Counted[$n.Text]) times)") }
        }
    }

    # The open world: from a minute after the first sample of 5,000 draws or more.
    $world = $null
    foreach ($f in $r.Frames) { if ($f.Draws -ge 5000) { $world = $f.At.AddSeconds(60); break } }
    $in = @($r.Frames | Where-Object { $world -and $_.At -ge $world -and $_.Draws -ge 2000 })
    if ($in.Count -ge 3) {
        $ms = [double[]]($in | ForEach-Object { $_.Ms })
        $card = [double[]]($in | Where-Object { $null -ne $_.Card } | ForEach-Object { $_.Card })
        $out.Add(("  frame, {0} samples in the world after its first minute: median {1:0.0} ms at {2:0} draws (p90 {3:0.0}, the longest {4:0.0}, {5} over 100 ms); preparing {6:0.0}; the card busy {7:0.0}; dropped without a pipeline {8:0} a frame" -f `
            $in.Count, (Get-Percentile $ms 0.5), (Get-Percentile ([double[]]($in | ForEach-Object { $_.Draws })) 0.5), (Get-Percentile $ms 0.9), ($ms | Measure-Object -Maximum).Maximum,
            @($ms | Where-Object { $_ -gt 100 }).Count, (Get-Percentile ([double[]]($in | ForEach-Object { $_.Preparing })) 0.5), $(if ($card.Count) { Get-Percentile $card 0.5 } else { 0 }),
            (Get-Percentile ([double[]]($in | ForEach-Object { $_.Dropped })) 0.5)))
    } elseif ($r.Name -ne 'warmup') {
        $out.Add("  frame: under 3 samples in the open world after its first minute ($($r.Frames.Count) frame lines in all): too short to read")
        $look.Add('too short in the open world for frame times')
    }
    $spread = @($r.Spread | Where-Object { $world -and $_.At -ge $world })
    if ($spread.Count) {
        $frames = ($spread | ForEach-Object { $_.Frames } | Measure-Object -Sum).Sum
        $out.Add(("  frame times in the world ({0} frames): median of the medians {1:0.0} ms, the worst p99 {2:0.0}, the longest frame {3:0.0}; {4} over 50 ms, {5} over 100 ms" -f `
            $frames, (Get-Percentile ([double[]]($spread | ForEach-Object { $_.Median })) 0.5), ($spread | ForEach-Object { $_.P99 } | Measure-Object -Maximum).Maximum,
            ($spread | ForEach-Object { $_.Longest } | Measure-Object -Maximum).Maximum, ($spread | ForEach-Object { $_.Over50 } | Measure-Object -Sum).Sum, ($spread | ForEach-Object { $_.Over100 } | Measure-Object -Sum).Sum))
    }
    if ($null -ne $r.BeingMade -and $r.BeingMade -gt 0) { $look.Add("pipelines were still being made at the end ($($r.BeingMade) a frame): the picture was not whole yet") }

    # Memory.
    $mem = @($r.Memory | Where-Object { $world -and $_.At -ge $world })
    if ($mem.Count) {
        $left = [double[]]($mem | ForEach-Object { $_.Left })
        $out.Add(("  memory in the world: private {0:0.0} GB at its start, {1:0.0} GB at the end, {2:0.0} GB at most; left to commit {3:0} MB at the lowest, {4:0} at the median" -f `
            ($mem[0].Private / 1024), ($mem[-1].Private / 1024), (($mem | ForEach-Object { $_.Private } | Measure-Object -Maximum).Maximum / 1024), ($left | Measure-Object -Minimum).Minimum, (Get-Percentile $left 0.5)))
        if (($left | Measure-Object -Minimum).Minimum -lt 150) { $look.Add('under 150 MB were left to commit at one moment: near the death by commit') }
    } elseif ($r.Memory.Count -eq 0) { $out.Add('  memory: no memory line (a build without diagnostics?)') }

    # The A/B phases, at like draws: phases of the world only.
    $phases = @($r.AB | Where-Object { $_.Draws -ge 2000 -and $_.Frames -ge 100 })
    if ($phases.Count -ge 4) {
        $switches = $phases | ForEach-Object { $_.On } | Where-Object { $_ } | Select-Object -Unique
        foreach ($s in $switches) {
            $on = [double[]]($phases | Where-Object { $_.On -eq $s } | ForEach-Object { $_.Median })
            $off = [double[]]($phases | Where-Object { $_.On -eq '' } | ForEach-Object { $_.Median })
            if ($on.Count -and $off.Count) {
                $d = (Get-Percentile $on 0.5) - (Get-Percentile $off 0.5)
                $out.Add(("  A/B {0}: {1} phases on, median of their medians {2:0.0} ms; {3} off, {4:0.0} ms; on minus off {5:+0.0;-0.0;0.0} ms (draws on {6:0}, off {7:0})" -f `
                    $s, $on.Count, (Get-Percentile $on 0.5), $off.Count, (Get-Percentile $off 0.5), $d,
                    (Get-Percentile ([double[]]($phases | Where-Object { $_.On -eq $s } | ForEach-Object { $_.Draws })) 0.5), (Get-Percentile ([double[]]($phases | Where-Object { $_.On -eq '' } | ForEach-Object { $_.Draws })) 0.5)))
                $look.Add(("A/B {0}: {1:+0.0;-0.0;0.0} ms with it on; it counts only if the draws on and off are alike and the phases agree" -f $s, $d))
            }
        }
    } elseif ($r.AB.Count) { $look.Add("an A/B run with under 4 phases in the world ($($r.AB.Count) in all): too short to compare") }

    # The watch for a flicker of the whole picture (VICTORY_POP_WATCH).
    if ($r.Watched) {
        $out.Add('  ' + (Format-Cut $r.Watched 260))
        $out.Add("  frames that differ from both neighbours in a quarter of the picture or more: $($r.Flickers.Count)")
        foreach ($f in ($r.Flickers | Select-Object -First 12)) { $out.Add("    $($f.Time.Substring(11)) UTC frame $($f.Frame): $($f.Blips) of 880 blocks; $(Format-Cut ($f.Text -replace '^.*?; in the two frames', 'in the two frames') 150)") }
        if ($r.Flickers.Count) { $look.Add("$($r.Flickers.Count) whole-picture flickers caught: their pictures are in the run's pictures folder (file names end in the frame number)") }
    }

    # What this run was made to show.
    $s = $specific[$r.Name]
    if ($s) {
        foreach ($t in @($s.Must)) { if ($t -and -not $r.Has[$t]) { $fail.Add("no line with `"$t`": the switch did not act") } }
        foreach ($t in @($s.Not)) { if ($t -and $r.Has[$t]) { $fail.Add("`"$t`" ($($r.Has[$t]) times)") } }
        foreach ($t in @($s.Show)) { if ($t -and $r.Last[$t]) { $out.Add('  ' + (Format-Cut $r.Last[$t] 420)) } }
    }

    # Kinds of warning the run with nothing set does not have.
    if ($defaults -and $defaults.Name -ne $r.Name) {
        $new = @($r.Warns.Keys | Where-Object { -not $defaults.Warns.ContainsKey($_) } | Sort-Object { - $r.Warns[$_] })
        if ($new.Count) {
            $out.Add("  warnings of $($new.Count) kinds that `"defaults`" does not have:")
            foreach ($k in ($new | Select-Object -First 6)) { $out.Add(("    {0,6}x {1}" -f $r.Warns[$k], $k)) }
            $look.Add("$($new.Count) kinds of warning that the run with nothing set does not have")
        }
    } else {
        $top = @($r.Warns.Keys | Sort-Object { - $r.Warns[$_] } | Select-Object -First 5)
        if ($top.Count) { $out.Add("  the most frequent warnings ($($r.Warns.Count) kinds):"); foreach ($k in $top) { $out.Add(("    {0,6}x {1}" -f $r.Warns[$k], $k)) } }
    }

    # Against the run with nothing set.
    if ($defaults -and $defaults.Name -ne $r.Name -and $in.Count -ge 3 -and $phases.Count -lt 4) {
        $dw = $null
        foreach ($f in $defaults.Frames) { if ($f.Draws -ge 5000) { $dw = $f.At.AddSeconds(60); break } }
        $din = @($defaults.Frames | Where-Object { $dw -and $_.At -ge $dw -and $_.Draws -ge 2000 })
        $dmem = @($defaults.Memory | Where-Object { $dw -and $_.At -ge $dw })
        if ($din.Count -ge 3) {
            $line = ("  against `"defaults`": frame {0:+0.0;-0.0;0.0} ms" -f ((Get-Percentile ([double[]]($in | ForEach-Object { $_.Ms })) 0.5) - (Get-Percentile ([double[]]($din | ForEach-Object { $_.Ms })) 0.5)))
            if ($mem.Count -and $dmem.Count) {
                $line += (", private at most {0:+0.0;-0.0;0.0} GB, left to commit at the median {1:+0;-0;0} MB" -f `
                    ((($mem | ForEach-Object { $_.Private } | Measure-Object -Maximum).Maximum - ($dmem | ForEach-Object { $_.Private } | Measure-Object -Maximum).Maximum) / 1024),
                    ((Get-Percentile ([double[]]($mem | ForEach-Object { $_.Left })) 0.5) - (Get-Percentile ([double[]]($dmem | ForEach-Object { $_.Left })) 0.5)))
            }
            $out.Add($line + ' (other routes and lengths: a hint, not a measurement)')
        }
    }

    $notes = [System.IO.Path]::ChangeExtension($r.Path, $null).TrimEnd('.') + '.notes.txt'
    if (Test-Path $notes) {
        $note = (Get-Content $notes -Raw).Trim()
        $out.Add("  you saw: $note")
        if ($note -and $note -ne 'nothing wrong seen') { $look.Add('what you saw in this run') }
    } else { $look.Add('the picture: nothing was written down for this run') }

    $verdict = if ($fail.Count) { 'FAIL' } elseif ($look.Count) { 'LOOK' } else { 'PASS' }
    foreach ($f in $fail) { $out.Add("  FAIL: $f") }
    foreach ($l in $look) { $out.Add("  LOOK: $l") }
    $out.Add("  -> $verdict")
    @{ Lines = $out; Verdict = $verdict; Why = (@($fail) + @($look) | Select-Object -First 2) -join '; ' }
}

# Which logs.
$logs = @()
if ($Files) {
    foreach ($f in $Files) { $p = (Resolve-Path $f).Path; $logs += @{ Name = [System.IO.Path]::GetFileNameWithoutExtension($p); Path = $p } }
} else {
    if (-not (Test-Path $Dir)) { Write-Host "No ${Dir}: run scripts\test-runs.ps1 first."; exit 1 }
    $order = 'warmup', 'defaults', 'filephys', 'blocks', 'bvhmiss', 'sweep', 'slab', 'chunk', 'holdpages', 'askfirst', 'framegen', 'kbm', 'tearing', 'flicker', 'flicker-main', 'small', 'sweepblocks', 'lean', 'vsync'
    $found = Get-ChildItem $Dir -Filter *.log | ForEach-Object { @{ Name = $_.BaseName; Path = $_.FullName } }
    $logs = @($order | ForEach-Object { $n = $_; $found | Where-Object { $_.Name -eq $n } }) + @($found | Where-Object { $_.Name -notin $order })
    if ($Run) { $logs = @($logs | Where-Object { $_.Name -in $Run }) }
}
if (-not $logs) { Write-Host 'No log to read.'; exit 1 }

$read = @()
foreach ($l in $logs) { Write-Host "reading $($l.Path) ..."; $read += , (Read-Run $l.Path $l.Name) }
$defaults = $read | Where-Object { $_.Name -eq 'defaults' } | Select-Object -First 1
$all = New-Object System.Collections.Generic.List[string]
$table = New-Object System.Collections.Generic.List[string]
$verdicts = @{}
foreach ($r in $read) {
    $w = Write-Run $r $defaults
    $all.AddRange([string[]]$w.Lines); $all.Add('')
    $verdicts[$r.Name] = $w.Verdict
    $table.Add(("  {0,-10} {1,-4}  {2}" -f $r.Name, $w.Verdict, $w.Why))
}
$all.Add('=== summary ==='); $all.AddRange([string[]]$table); $all.Add('')
if (-not $Files -and -not $Run) {
    $gate = 'warmup', 'defaults'
    $missing = @($gate | Where-Object { -not $verdicts.ContainsKey($_) })
    $failed = @($gate | Where-Object { $verdicts[$_] -eq 'FAIL' })
    if ($missing) { $all.Add("The gate is not run yet: $($missing -join ', '). Nothing can be said about main.") }
    elseif ($failed) { $all.Add("NOT ready for main: $($failed -join ', ') failed. These are the runs with nothing set.") }
    else {
        $all.Add('The runs with nothing set did not fail: with the picture right in them (what you saw), the defaults can go to main.')
        $bad = @($verdicts.Keys | Where-Object { $_ -notin $gate -and $verdicts[$_] -eq 'FAIL' })
        if ($bad) { $all.Add("Switches whose runs failed, to be left off and looked into (they are off unless set): $($bad -join ', ').") }
    }
    $all.Add('For comparison, the last runs before this work: 47-52 ms a frame walking at about 8,000 draws (40 standing); private 28-30 GB; 0.2-1.3 GB left to commit.')
}
$all | ForEach-Object { Write-Host $_ }
if (-not $Files -and -not $Run) { Set-Content -Path (Join-Path $Dir 'summary.txt') -Value $all -Encoding utf8; Write-Host "(written to $(Join-Path $Dir 'summary.txt'))" }
