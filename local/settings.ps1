# A settings window for play.ps1 (Settings.cmd opens it). The choices are kept in victory-settings.json next to
# this file; play.ps1 takes them (after its defaults, before -More; a parameter on its command line wins) unless it is
# given -NoSaved, as tools\trial.ps1 does, so measurements never take them.
#
#   .\settings.ps1                      the window
#   . .\settings.ps1 -NoWindow          only the functions below (for tests); -File names another JSON file
#   .\settings.ps1 -BuildOnly           builds the window without showing it, prints its size and closes it
#
# The file: the launcher's own choices plus the VICTORY_ switches that differ from play.ps1's defaults ('' takes
# one of play.ps1's away):
#   { "console": "series-s", "rayTracing": false, "windowMax": "", "build": "lean", "pinSubmit": false,
#     "plain": false, "switches": { "VICTORY_UPSCALER": "7", "VICTORY_EVICT": "0" } }
# Only switches that differ are written, so play.ps1's defaults (and -Plain) still decide the rest.
#
# Dot-sourced with -NoWindow it only defines functions: nothing is set at the top apart from the three parameters
# themselves, and what the window's functions keep between calls is named $script:Leonida*, so a caller's own
# variables stay as they were.
param([switch]$NoWindow, [switch]$BuildOnly, [string]$File = "$PSScriptRoot\victory-settings.json")

# ---- the choices (no window needed) ----

# What the window shows when nothing is saved: play.ps1's own defaults.
function Get-DefaultChoices {
    [ordered]@{
        console = 'series-s'; upscaler = 'taa'; frameGen = $false; rayTracing = $false; windowMax = ''; fullscreen = $false; fpsCap = 0; build = 'lean'
        ambient = 0.8; ambientHold = $true; evict = $true; wcNoBack = $true; textureMax = 'off'; pinSubmit = $false; plain = $false
        mouse = 'stick'; mouseSens = 1.0; invertY = $false; extra = ''
    }
}

function Format-Tenths([double]$Value) { $Value.ToString('0.0', [System.Globalization.CultureInfo]::InvariantCulture) }
# A number with at most one decimal (a dot) between Min and Max, or $null.
function ConvertFrom-Tenths([string]$Text, [double]$Min, [double]$Max) {
    $d = 0.0
    $ok = [double]::TryParse($Text, [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$d)
    if ($ok -and $d -ge $Min -and $d -le $Max -and [math]::Round($d, 1) -eq $d) { $d } else { $null }
}

# The "Extra switches" box: one VICTORY_NAME=value per line; blank lines and lines starting with # are skipped;
# NAME= (nothing after =) takes the switch away. Returns Ok, Switches (in order) and Errors.
function Test-ExtraSwitches([string]$Text) {
    $map = [ordered]@{}; $errors = @(); $n = 0
    foreach ($raw in ("$Text" -split "`r?`n")) {
        $n++; $line = $raw.Trim()
        if ($line -eq '' -or $line.StartsWith('#')) { continue }
        $eq = $line.IndexOf('=')
        if ($eq -lt 1) { $errors += "line ${n}: '$line' is not NAME=value"; continue }
        $name = $line.Substring(0, $eq).Trim(); $value = $line.Substring($eq + 1).Trim()
        if ($name -cnotmatch '^VICTORY_[A-Z0-9_]+$') { $errors += "line ${n}: '$name' is not a VICTORY_ name (capitals, digits, _)"; continue }
        if ($value.Length -ge 2 -and (($value[0] -eq "'" -and $value[-1] -eq "'") -or ($value[0] -eq '"' -and $value[-1] -eq '"'))) {
            if ($value[0] -eq "'") { $value = $value.Substring(1, $value.Length - 2) -replace "''", "'" }
            else { $value = $value.Substring(1, $value.Length - 2) }
        }
        $map[$name] = $value
    }
    [pscustomobject]@{ Ok = ($errors.Count -eq 0); Switches = $map; Errors = $errors }
}

# What is wrong with a set of choices (nothing: all good).
function Test-Choices($Choices) {
    $errors = @()
    if ($Choices.console -notin 'series-s', 'series-x') { $errors += "console '$($Choices.console)' is not series-s or series-x" }
    if ($Choices.windowMax -and $Choices.windowMax -notmatch '^\d{2,5}x\d{2,5}$') { $errors += "window size '$($Choices.windowMax)' is not WIDTHxHEIGHT (e.g. 1600x900)" }
    if ($Choices.build -notmatch '^[a-z0-9-]+$') { $errors += "build '$($Choices.build)' is not a build name" }
    foreach ($e in (Test-ExtraSwitches $Choices.extra).Errors) { $errors += "extra switches, $e" }
    , $errors
}

# The VICTORY_ switches the choices set beyond play.ps1's defaults (the extra box last, so it wins).
function ConvertTo-SwitchMap($Choices) {
    $m = [ordered]@{}
    if ($Choices.console -eq 'series-s' -and $Choices.upscaler -eq 'fsr') { $m.VICTORY_UPSCALER = '7' }
    if ([math]::Round([double]$Choices.ambient, 2) -ne 0.8) { $m.VICTORY_AMBIENT = Format-Tenths $Choices.ambient }
    if (-not $Choices.ambientHold) { $m.VICTORY_AMBIENT_HOLD = '0' }
    if (-not $Choices.evict) { $m.VICTORY_EVICT = '0' }
    if (-not $Choices.wcNoBack) { $m.VICTORY_WC_NO_BACK = '0' }
    if ($Choices.textureMax -and $Choices.textureMax -ne 'off') { $m.VICTORY_TEXTURE_MAX = "$($Choices.textureMax)" }
    if ($Choices.mouse -and $Choices.mouse -ne 'stick') { $m.VICTORY_MOUSE = "$($Choices.mouse)" }
    if ([math]::Round([double]$Choices.mouseSens, 2) -ne 1.0) { $m.VICTORY_MOUSE_SENS = Format-Tenths $Choices.mouseSens }
    if ($Choices.invertY) { $m.VICTORY_MOUSE_INVERT_Y = '1' }
    $x = Test-ExtraSwitches $Choices.extra
    if (-not $x.Ok) { throw ('Extra switches: ' + ($x.Errors -join '; ')) }
    foreach ($k in $x.Switches.Keys) { $m[$k] = $x.Switches[$k] }
    $m
}

# The arguments for play.ps1 that give these choices ('' for the defaults).
function ConvertTo-PlayCommand($Choices) {
    $a = @()
    if ($Choices.console -ne 'series-s') { $a += "-Console $($Choices.console)" }
    if ($Choices.rayTracing) { $a += '-RayTracing' }
    if ($Choices.windowMax) { $a += "-WindowMax $($Choices.windowMax)" }
    if ($Choices.build -and $Choices.build -ne 'lean') { $a += "-Build $($Choices.build)" }
    if ($Choices.pinSubmit) { $a += '-PinSubmit' }
    if ($Choices.fullscreen) { $a += '-Fullscreen' }
    if ($Choices.frameGen) { $a += '-FrameGen' } elseif ($Choices.upscaler -eq 'pcfsr') { $a += '-FsrPc' }
    if ([double]$Choices.fpsCap -gt 0) { $a += '-FpsCap ' + ([double]$Choices.fpsCap).ToString([System.Globalization.CultureInfo]::InvariantCulture) }
    if ($Choices.plain) { $a += '-Plain' }
    $m = ConvertTo-SwitchMap $Choices
    if ($m.Count) { $a += '-More @{' + (($m.Keys | ForEach-Object { "$_='" + ($m[$_] -replace "'", "''") + "'" }) -join '; ') + '}' }
    $a -join ' '
}

function Save-Choices($Choices, [string]$Path) {
    $errors = Test-Choices $Choices
    if ($errors.Count) { throw ($errors -join '; ') }
    $saved = [ordered]@{
        console = "$($Choices.console)"; rayTracing = [bool]$Choices.rayTracing; windowMax = "$($Choices.windowMax)"
        build = "$($Choices.build)"; pinSubmit = [bool]$Choices.pinSubmit; plain = [bool]$Choices.plain; fullscreen = [bool]$Choices.fullscreen
        fpsCap = [double]$Choices.fpsCap; fsrPc = ($Choices.upscaler -eq 'pcfsr' -or [bool]$Choices.frameGen); frameGen = [bool]$Choices.frameGen
        switches = ConvertTo-SwitchMap $Choices
    }
    $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
    [System.IO.File]::WriteAllText($full, (ConvertTo-Json $saved -Depth 4), (New-Object System.Text.UTF8Encoding $false))
}

# The saved choices, or the defaults (no file, or one that cannot be read: then $script:LeonidaReadWarning says why).
# A switch the window has no control for, or a value its control cannot show, goes to the extra box unchanged.
function Read-Choices([string]$Path) {
    $script:LeonidaReadWarning = ''
    $c = Get-DefaultChoices
    if (-not $Path -or -not (Test-Path -LiteralPath $Path)) { return $c }
    try { $o = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json }
    catch { $script:LeonidaReadWarning = "Could not read ${Path}: $($_.Exception.Message)"; Write-Warning $script:LeonidaReadWarning; return $c }
    if (-not $o) { return $c }
    foreach ($k in 'console', 'windowMax', 'build') { if ($null -ne $o.$k -and "$($o.$k)" -ne '') { $c[$k] = "$($o.$k)" } }
    foreach ($k in 'rayTracing', 'pinSubmit', 'plain', 'fullscreen', 'frameGen') { if ($null -ne $o.$k) { $c[$k] = [bool]$o.$k } }
    if ([bool]$o.fsrPc -or [bool]$o.frameGen) { $c.upscaler = 'pcfsr' }
    if ($null -ne $o.fpsCap) { $d = 0.0; if ([double]::TryParse("$($o.fpsCap)", [System.Globalization.NumberStyles]::Float, [System.Globalization.CultureInfo]::InvariantCulture, [ref]$d) -and $d -ge 0 -and $d -le 60) { $c.fpsCap = [math]::Round($d) } }
    if ($c.console -notin 'series-s', 'series-x') { $script:LeonidaReadWarning = "Saved console '$($c.console)' not known: Series S shown."; $c.console = 'series-s' }
    $extra = @()
    if ($o.switches) {
        foreach ($p in $o.switches.PSObject.Properties) {
            $n = $p.Name; $v = "$($p.Value)"; $used = $true
            switch -CaseSensitive ($n) {
                'VICTORY_UPSCALER' { if ($c.upscaler -eq 'pcfsr') { } elseif ($v -eq '7') { $c.upscaler = 'fsr' } elseif ($v -eq '6') { $c.upscaler = 'taa' } else { $used = $false } }
                'VICTORY_AMBIENT' { $d = ConvertFrom-Tenths $v 0.0 1.5; if ($null -ne $d) { $c.ambient = $d } else { $used = $false } }
                'VICTORY_AMBIENT_HOLD' { if ($v -eq '0') { $c.ambientHold = $false } else { $used = $false } }
                'VICTORY_EVICT' { if ($v -eq '0') { $c.evict = $false } elseif ($v -eq '1') { $c.evict = $true } else { $used = $false } }
                'VICTORY_WC_NO_BACK' { if ($v -eq '0') { $c.wcNoBack = $false } elseif ($v -eq '1') { $c.wcNoBack = $true } else { $used = $false } }
                'VICTORY_TEXTURE_MAX' { if ($v -in 'auto', '1024', '512') { $c.textureMax = $v } elseif ($v -eq '0') { $c.textureMax = 'off' } else { $used = $false } }
                'VICTORY_MOUSE' { if ($v -in 'stick', 'device', 'both', 'off') { $c.mouse = $v } else { $used = $false } }
                'VICTORY_MOUSE_SENS' { $d = ConvertFrom-Tenths $v 0.2 5.0; if ($null -ne $d) { $c.mouseSens = $d } else { $used = $false } }
                'VICTORY_MOUSE_INVERT_Y' { if ($v -eq '1') { $c.invertY = $true } elseif ($v -eq '0') { $c.invertY = $false } else { $used = $false } }
                default { $used = $false }
            }
            if (-not $used) { $extra += "$n=$v" }
        }
    }
    $c.extra = $extra -join "`r`n"
    $c
}

# ---- the window ----

# The value behind each item of the window's lists, in the lists' order.
function Get-ListValues {
    @{ console = 'series-s', 'series-x'; upscaler = 'taa', 'pcfsr', 'fsr'; texture = 'off', 'auto', '1024', '512'
       mouse = 'stick', 'device', 'both', 'off'; sizes = '(none)', '1280x720', '1920x1080', '2560x1440' }
}

function New-Point([int]$X, [int]$Y) { New-Object System.Drawing.Point($X, $Y) }
function New-Size([int]$W, [int]$H) { New-Object System.Drawing.Size($W, $H) }

# Each control gets the next tab stop; its label, the hint and the control share one tooltip.
function Add-Control($Parent, $Control, [int]$X, [int]$Y, [int]$W, [int]$H, [string]$Tip) {
    $Control.Location = New-Point $X $Y; $Control.Size = New-Size $W $H
    $Control.TabIndex = $script:LeonidaTabNext++
    if ($Tip) { $script:LeonidaTip.SetToolTip($Control, $Tip) }
    $Parent.Controls.Add($Control); $Control
}
function Add-Label($Parent, [string]$Text, [int]$X, [int]$Y, [int]$W, [string]$Tip, [switch]$Grey) {
    $l = New-Object System.Windows.Forms.Label
    $l.Text = $Text; $l.AutoEllipsis = $true; $l.Location = New-Point $X ($Y + 4); $l.Size = New-Size $W 17
    if ($Grey) { $l.ForeColor = [System.Drawing.SystemColors]::GrayText }
    if ($Tip) { $script:LeonidaTip.SetToolTip($l, $Tip) }
    $Parent.Controls.Add($l); $l
}
function New-Group($Form, [string]$Text, [int]$Y, [int]$H) {
    $g = New-Object System.Windows.Forms.GroupBox
    $g.Text = $Text; $g.Location = New-Point 10 $Y; $g.Size = New-Size 580 $H; $g.TabIndex = $script:LeonidaTabNext++
    $Form.Controls.Add($g); $g
}
# A row: label (x 12), control (x 166, 165 wide), grey hint (x 340).
function Add-Row($Group, [int]$Y, [string]$Label, $Control, [string]$Hint, [string]$Tip, [int]$H = 23) {
    [void](Add-Label $Group $Label 12 $Y 150 $Tip)
    [void](Add-Control $Group $Control 166 $Y 165 $H $Tip)
    Add-Label $Group $Hint 340 $Y 228 $Tip -Grey
}
function New-Combo([string[]]$Items, [switch]$Editable) {
    $c = New-Object System.Windows.Forms.ComboBox
    $c.DropDownStyle = if ($Editable) { 'DropDown' } else { 'DropDownList' }
    [void]$c.Items.AddRange([object[]]$Items); $c
}
function Add-Check($Group, [int]$Y, [string]$Text, [string]$Hint, [string]$Tip) {
    $b = New-Object System.Windows.Forms.CheckBox
    $b.Text = $Text
    [void](Add-Control $Group $b 14 ($Y + 2) 320 20 $Tip)
    [void](Add-Label $Group $Hint 340 $Y 228 $Tip -Grey)
    $b
}

function New-SettingsForm {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $script:LeonidaTabNext = 0
    $ui = @{}
    $f = New-Object System.Windows.Forms.Form
    $f.SuspendLayout()
    $f.AutoScaleDimensions = New-Object System.Drawing.SizeF(96, 96)
    $f.AutoScaleMode = [System.Windows.Forms.AutoScaleMode]::Dpi
    $f.Font = [System.Drawing.SystemFonts]::MessageBoxFont
    $f.Text = 'VIctory settings'
    $f.FormBorderStyle = 'FixedDialog'; $f.MaximizeBox = $false; $f.MinimizeBox = $true
    $f.StartPosition = 'CenterScreen'; $f.ShowInTaskbar = $true
    $f.ClientSize = New-Size 600 693
    $script:LeonidaTip = New-Object System.Windows.Forms.ToolTip
    $script:LeonidaTip.AutoPopDelay = 20000; $script:LeonidaTip.InitialDelay = 400
    $mono = New-Object System.Drawing.Font('Consolas', 9)

    # Picture
    $g = New-Group $f 'Picture' 6 247; $y = 18
    $ui.console = New-Combo 'Series S (default)', 'Series X'
    $ui.consoleHint = Add-Row $g $y 'Console profile' $ui.console 'Series S fits this PC' 'Series S fits 32 GB of RAM and a 16 GB card. Series X took 40-46 GB of memory in the AMD fork''s measurements.'; $y += 25
    $ui.upscaler = New-Combo "The title's TAA (default)", 'AMD FSR 4 (PC SDK)', 'Console FSR'
    $ui.upscalerHint = Add-Row $g $y 'Upscaler' $ui.upscaler 'FSR 4: AMD''s DLLs; console FSR: grid' 'Series S only. The title''s own TAA stays sharp; the console build of FSR goes dark with a fine grid while the camera turns (VICTORY_UPSCALER 6 or 7).'; $y += 25
    $ui.frameGen = Add-Check $g $y 'Frame generation (FSR 3)' 'about twice the frames shown; AFMF off' 'AMD''s FSR 3 frame generation on the title''s frames, fed by its motion and depth (-FrameGen; uses AMD FSR 4 for the upscale). Needs AMD''s DLLs in D:\LEONIDA\fidelityfx. Turn the driver''s AFMF off with it.'; $y += 25
    $ui.rayTracing = Add-Check $g $y 'Ray-traced indirect light' 'about a third slower' 'The title''s ray-traced indirect light: lit interiors, about a third slower (-RayTracing).'; $y += 25
    $ui.windowMax = New-Combo (Get-ListValues).sizes -Editable
    $ui.windowHint = Add-Row $g $y 'Window size limit' $ui.windowMax '(none): the title''s own size' 'The largest size the game window takes (-WindowMax). Pick one or type WIDTHxHEIGHT, e.g. 1600x900.'; $y += 25
    $ui.fullscreen = Add-Check $g $y 'Borderless full screen' 'for the driver''s frame generation (AFMF)' 'The window loses its frame and takes the whole monitor a few seconds after it appears (-Fullscreen). The AMD driver''s frame generation (AFMF) wants full screen; add victory.exe (cool_fox-main\target\lean) to the driver''s software, not the title''s exe.'; $y += 25
    $ui.fpsCap = New-Object System.Windows.Forms.NumericUpDown
    $ui.fpsCap.Minimum = 0; $ui.fpsCap.Maximum = 60; $ui.fpsCap.Increment = 1; $ui.fpsCap.DecimalPlaces = 0
    [void](Add-Row $g $y 'Frame rate cap' $ui.fpsCap '0: none; for frame generation' 'Frames begin at most this many times a second (-FpsCap, VICTORY_FPS_CAP). A frame generator outside the game (Lossless Scaling, AFMF) works best from an even rate: set it a little under what the place gives, e.g. 12-13 in the open world. 0: the title''s own 30.'); $y += 25
    $ui.ambient = New-Object System.Windows.Forms.NumericUpDown
    $ui.ambient.Minimum = 0; $ui.ambient.Maximum = 1.5; $ui.ambient.Increment = 0.1; $ui.ambient.DecimalPlaces = 1
    [void](Add-Row $g $y 'Indoor light strength' $ui.ambient '0.0-1.5; higher = brighter rooms' 'Without ray tracing a room''s light is estimated from what the picture shows; this is how strongly (VICTORY_AMBIENT, default 0.8).'); $y += 25
    $ui.ambientHold = Add-Check $g $y 'Hold light when the window leaves the view' 'no black wall as you turn' 'Keeps the light that left the picture for some seconds, so turning from a window to a wall does not go black (VICTORY_AMBIENT_HOLD; off = 0).'

    # Speed and memory
    $g = New-Group $f 'Speed and memory' 257 147; $y = 18
    $ui.build = New-Combo 'lean (fastest, default)', 'zen2 (diagnostics)'
    $ui.buildNames = [System.Collections.ArrayList]@('lean', 'zen2')
    [void](Add-Row $g $y 'Build' $ui.build 'lean is 1-2 fps faster' 'lean: the fastest build (default). zen2: the same code with diagnostics (counters, timers, frame account), 1-2 fps slower (-Build).'); $y += 25
    $ui.evict = Add-Check $g $y 'Take textures off a full card' 'off: textures wait instead' 'When the card is full, copies of textures only stale slots still hold are taken off it (VICTORY_EVICT; off = 0: textures wait as before).'; $y += 25
    $ui.wcNoBack = Add-Check $g $y 'Leave shader writes on the card' 'off if a scene goes dark or flickers' 'What shaders write into big write-combined buffers is not fetched back to the game''s memory, which its processor does not read (VICTORY_WC_NO_BACK; off = 0). 3-4 % faster.'; $y += 25
    $ui.textureMax = New-Combo 'off (default)', 'auto', '1024', '512'
    [void](Add-Row $g $y 'Texture size cap' $ui.textureMax 'smaller: less card memory, blurrier' 'The largest texture side kept on the card (VICTORY_TEXTURE_MAX). auto: 1024, then 512 from 92 % of the card''s memory. off: no cap.'); $y += 25
    $ui.pinSubmit = Add-Check $g $y 'Pin the submitting thread to its own core' 'core 7; gain not proven' 'Keeps VIctory''s submitting thread on physical core 7, where the title pins none of its threads (-PinSubmit). Not shown to help.'

    # Mouse and keyboard
    $g = New-Group $f 'Mouse and keyboard' 408 97; $y = 18
    $ui.mouse = New-Combo 'stick (default)', 'device', 'both', 'off'
    [void](Add-Row $g $y 'Mouse mode' $ui.mouse 'stick: mouse = right stick; F8 frees it' 'stick: the mouse moves the right stick; device: the game sees a mouse; both; off: no mouse (VICTORY_MOUSE).'); $y += 25
    $sensTip = 'How far the view turns for a move of the mouse, 0.2-5.0 (VICTORY_MOUSE_SENS, default 1.0).'
    [void](Add-Label $g 'Mouse sensitivity' 12 $y 150 $sensTip)
    $ui.sens = New-Object System.Windows.Forms.TrackBar
    $ui.sens.Minimum = 2; $ui.sens.Maximum = 50; $ui.sens.SmallChange = 1; $ui.sens.LargeChange = 5
    $ui.sens.TickStyle = 'None'; $ui.sens.AutoSize = $false
    [void](Add-Control $g $ui.sens 160 $y 177 24 $sensTip)
    $ui.sensValue = Add-Label $g '1.0' 340 $y 30 $sensTip
    [void](Add-Label $g 'how fast the view turns' 372 $y 196 $sensTip -Grey); $y += 25
    $ui.invertY = Add-Check $g $y 'Invert mouse Y' 'mouse up looks down' 'Moving the mouse up looks down (VICTORY_MOUSE_INVERT_Y).'

    # Advanced
    $g = New-Group $f 'Advanced' 509 101; $y = 18
    $ui.plain = Add-Check $g $y 'Safe mode (recent additions off)' 'tells whether a fault is new' 'Turns off what was added on 2026-11-27 (soft views, renderer ports, the upscaler line, light hold, texture eviction): the settings of 2026-11-26 with the same binary (-Plain).'; $y += 25
    $extraTip = 'Any other switch, one VICTORY_NAME=value per line. NAME= with nothing after = takes one of play.ps1''s defaults away. Lines starting with # are skipped.'
    [void](Add-Label $g 'Extra switches' 12 $y 150 $extraTip)
    $ui.extraHint = New-Object System.Windows.Forms.Label
    $ui.extraHint.Text = "one NAME=value a line;`nNAME= removes one"; $ui.extraHint.ForeColor = [System.Drawing.SystemColors]::GrayText
    $ui.extraHint.Location = New-Point 12 ($y + 20); $ui.extraHint.Size = New-Size 152 30
    $script:LeonidaTip.SetToolTip($ui.extraHint, $extraTip); $g.Controls.Add($ui.extraHint)
    $ui.extra = New-Object System.Windows.Forms.TextBox
    $ui.extra.Multiline = $true; $ui.extra.AcceptsReturn = $true; $ui.extra.ScrollBars = 'Vertical'; $ui.extra.WordWrap = $false
    $ui.extra.Font = $mono
    [void](Add-Control $g $ui.extra 166 ($y + 1) 402 50 $extraTip)

    # The command these choices give, and the buttons
    $ui.command = New-Object System.Windows.Forms.TextBox
    $ui.command.ReadOnly = $true; $ui.command.Multiline = $true; $ui.command.WordWrap = $true; $ui.command.Font = $mono
    [void](Add-Control $f $ui.command 10 616 580 34 'The play.ps1 command these choices give (Play runs it).')
    $ui.status = New-Object System.Windows.Forms.Label
    $ui.status.AutoEllipsis = $true; $ui.status.Location = New-Point 10 661; $ui.status.Size = New-Size 120 17
    $f.Controls.Add($ui.status)
    $x = 136
    foreach ($b in @(@('play', 'Play', 80, 'Saves, closes this window and starts play.ps1 in a new window.'),
                     @('save', 'Save', 80, 'Saves the choices; play.ps1 and Play.cmd take them.'),
                     @('defaults', 'Defaults', 80, 'Shows play.ps1''s defaults (not saved until Save or Play).'),
                     @('logs', 'Open logs folder', 110, '%LOCALAPPDATA%\victory\logs: a log of every run (the newest 10).'),
                     @('close', 'Close', 80, 'Closes without saving.'))) {
        $btn = New-Object System.Windows.Forms.Button
        $btn.Text = $b[1]; $btn.UseVisualStyleBackColor = $true
        $ui[$b[0]] = Add-Control $f $btn $x 656 $b[2] 27 $b[3]
        $x += $b[2] + 6
    }
    $f.AcceptButton = $ui.play
    $f.CancelButton = $ui.close
    $ui.form = $f
    $script:LeonidaUi = $ui

    $changed = { Update-Command }
    foreach ($k in 'console', 'upscaler', 'build', 'textureMax', 'mouse') { $ui[$k].Add_SelectedIndexChanged($changed) }
    foreach ($k in 'rayTracing', 'frameGen', 'fullscreen', 'ambientHold', 'evict', 'wcNoBack', 'pinSubmit', 'plain', 'invertY') { $ui[$k].Add_CheckedChanged($changed) }
    $ui.windowMax.Add_TextChanged($changed); $ui.ambient.Add_ValueChanged($changed); $ui.fpsCap.Add_ValueChanged($changed); $ui.extra.Add_TextChanged($changed)
    $ui.sens.Add_ValueChanged({ $script:LeonidaUi.sensValue.Text = Format-Tenths ($script:LeonidaUi.sens.Value / 10.0); Update-Command })
    $ui.play.Add_Click({ Invoke-Guarded { Invoke-Play } })
    $ui.save.Add_Click({ Invoke-Guarded { if (Save-FromForm) { Set-Status "Saved." } } })
    $ui.defaults.Add_Click({ Invoke-Guarded { Set-FormValues (Get-DefaultChoices); Set-Status 'Defaults shown, not saved.' } })
    $ui.logs.Add_Click({ Invoke-Guarded {
        $logs = Join-Path $env:LOCALAPPDATA 'victory\logs'
        New-Item -ItemType Directory -Force $logs | Out-Null
        Start-Process explorer.exe $logs } })
    $ui.close.Add_Click({ $script:LeonidaUi.form.Close() })

    $f.ResumeLayout($false)
    $f.PerformLayout()
    $f
}

function Set-FormValues($Choices) {
    $ui = $script:LeonidaUi
    $script:LeonidaLoading = $true
    try { Set-FormValuesNow $Choices } finally { $script:LeonidaLoading = $false }
    Update-Command
}
function Set-FormValuesNow($Choices) {
    $ui = $script:LeonidaUi; $lists = Get-ListValues
    $ui.console.SelectedIndex = [math]::Max(0, [array]::IndexOf($lists.console, "$($Choices.console)"))
    $ui.upscaler.SelectedIndex = [math]::Max(0, [array]::IndexOf($lists.upscaler, "$($Choices.upscaler)"))
    $ui.frameGen.Checked = [bool]$Choices.frameGen
    $ui.rayTracing.Checked = [bool]$Choices.rayTracing
    $ui.windowMax.Text = if ($Choices.windowMax) { "$($Choices.windowMax)" } else { '(none)' }
    $i = $ui.buildNames.IndexOf("$($Choices.build)")
    if ($i -lt 0) { $i = $ui.buildNames.Add("$($Choices.build)"); [void]$ui.build.Items.Add("$($Choices.build)") }
    $ui.build.SelectedIndex = $i
    $ui.ambient.Value = [decimal][math]::Min(1.5, [math]::Max(0.0, [double]$Choices.ambient))
    $ui.ambientHold.Checked = [bool]$Choices.ambientHold
    $ui.fpsCap.Value = [decimal][math]::Min(60, [math]::Max(0, [double]$Choices.fpsCap))
    $ui.evict.Checked = [bool]$Choices.evict
    $ui.wcNoBack.Checked = [bool]$Choices.wcNoBack
    $ui.textureMax.SelectedIndex = [math]::Max(0, [array]::IndexOf($lists.texture,"$($Choices.textureMax)"))
    $ui.pinSubmit.Checked = [bool]$Choices.pinSubmit
    $ui.fullscreen.Checked = [bool]$Choices.fullscreen
    $ui.plain.Checked = [bool]$Choices.plain
    $ui.mouse.SelectedIndex = [math]::Max(0, [array]::IndexOf($lists.mouse,"$($Choices.mouse)"))
    $ui.sens.Value = [int][math]::Min(50, [math]::Max(2, [math]::Round([double]$Choices.mouseSens * 10)))
    $ui.sensValue.Text = Format-Tenths ($ui.sens.Value / 10.0)
    $ui.invertY.Checked = [bool]$Choices.invertY
    $ui.extra.Text = (("$($Choices.extra)" -split "`r?`n") -join "`r`n")
}

function Get-FormValues {
    $ui = $script:LeonidaUi; $lists = Get-ListValues
    $size = $ui.windowMax.Text.Trim()
    if ($size -eq '(none)') { $size = '' }
    [ordered]@{
        console = $lists.console[$ui.console.SelectedIndex]
        upscaler = $lists.upscaler[$ui.upscaler.SelectedIndex]; frameGen = $ui.frameGen.Checked
        rayTracing = $ui.rayTracing.Checked; windowMax = $size
        build = $ui.buildNames[$ui.build.SelectedIndex]
        fpsCap = [double]$ui.fpsCap.Value
        ambient = [double]$ui.ambient.Value; ambientHold = $ui.ambientHold.Checked; evict = $ui.evict.Checked; wcNoBack = $ui.wcNoBack.Checked
        textureMax = $lists.texture[$ui.textureMax.SelectedIndex]
        pinSubmit = $ui.pinSubmit.Checked; plain = $ui.plain.Checked; fullscreen = $ui.fullscreen.Checked
        mouse = $lists.mouse[$ui.mouse.SelectedIndex]; mouseSens = $ui.sens.Value / 10.0; invertY = $ui.invertY.Checked
        extra = $ui.extra.Text
    }
}

function Set-Status([string]$Text, [switch]$Bad) {
    $script:LeonidaUi.status.Text = $Text
    $script:LeonidaUi.status.ForeColor = if ($Bad) { [System.Drawing.Color]::Firebrick } else { [System.Drawing.SystemColors]::ControlText }
    $script:LeonidaTip.SetToolTip($script:LeonidaUi.status, $Text)
}

# The command line, the controls safe mode or Series X make moot, and what is wrong (in red).
function Update-Command {
    $ui = $script:LeonidaUi
    if ($script:LeonidaLoading) { return }
    $c = Get-FormValues
    $ui.upscaler.Enabled = $c.console -eq 'series-s' -and -not $c.plain
    $ui.frameGen.Enabled = $c.console -eq 'series-s'
    $ui.ambientHold.Enabled = -not $c.plain; $ui.evict.Enabled = -not $c.plain; $ui.wcNoBack.Enabled = -not $c.plain
    $errors = Test-Choices $c
    $badSize = $c.windowMax -and $c.windowMax -notmatch '^\d{2,5}x\d{2,5}$'
    if ($badSize) { $ui.windowHint.ForeColor = [System.Drawing.Color]::Firebrick; $ui.windowHint.Text = 'type WIDTHxHEIGHT, e.g. 1600x900' }
    else { $ui.windowHint.ForeColor = [System.Drawing.SystemColors]::GrayText; $ui.windowHint.Text = '(none): the title''s own size' }
    $ui.extraHint.ForeColor = if ((Test-ExtraSwitches $c.extra).Ok) { [System.Drawing.SystemColors]::GrayText } else { [System.Drawing.Color]::Firebrick }
    if ($errors.Count) {
        $ui.command.Text = 'To fix: ' + ($errors -join '; ')
        Set-Status 'Not valid (see below)' -Bad
        $script:LeonidaShowsError = $true
    } else {
        $ui.command.Text = (".\play.ps1 " + (ConvertTo-PlayCommand $c)).TrimEnd()
        if ($script:LeonidaShowsError) { Set-Status ''; $script:LeonidaShowsError = $false }
    }
}

function Save-FromForm {
    $c = Get-FormValues
    $errors = Test-Choices $c
    if ($errors.Count) {
        [void][System.Windows.Forms.MessageBox]::Show($script:LeonidaUi.form, ($errors -join "`n"), 'Not saved', 'OK', 'Warning')
        return $false
    }
    Save-Choices $c $script:LeonidaSettingsFile
    $true
}

function Invoke-Play {
    if (-not (Save-FromForm)) { return }
    $c = Get-FormValues
    $play = Join-Path $script:LeonidaSettingsDir 'play.ps1'
    $settingsFile = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($script:LeonidaSettingsFile)
    $cmd = "`$env:LEONIDA_SETTINGS_FILE = '$($settingsFile -replace "'", "''")'; & '$($play -replace "'", "''")' $(ConvertTo-PlayCommand $c)"
    $encoded = [Convert]::ToBase64String([System.Text.Encoding]::Unicode.GetBytes($cmd))
    Start-Process powershell -WorkingDirectory $script:LeonidaSettingsDir -WindowStyle Normal -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-NoExit', '-EncodedCommand', $encoded
    $script:LeonidaUi.form.Close()
}

function Invoke-Guarded([scriptblock]$Action) {
    try { & $Action }
    catch { [void][System.Windows.Forms.MessageBox]::Show($script:LeonidaUi.form, "$($_.Exception.Message)", 'VIctory settings', 'OK', 'Error') }
}

# Opens the window on the choices in $Path; Play starts $Dir\play.ps1. -BuildOnly: built, measured and closed unseen.
function Show-SettingsWindow([string]$Path, [string]$Dir, [switch]$BuildOnly) {
    $script:LeonidaSettingsFile = $Path; $script:LeonidaSettingsDir = $Dir
    try {
        # Sharp at 125-150 % scaling (powershell.exe is not DPI aware by itself); must come before the first window.
        try {
            Add-Type -Namespace Leonida -Name Dpi -MemberDefinition '[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool SetProcessDPIAware();'
            [void][Leonida.Dpi]::SetProcessDPIAware()
        } catch { }
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        [System.Windows.Forms.Application]::EnableVisualStyles()
        $form = New-SettingsForm
        Set-FormValues (Read-Choices $Path)
        if ($script:LeonidaReadWarning) { Set-Status $script:LeonidaReadWarning -Bad }
        if ($BuildOnly) {
            $g = $form.CreateGraphics(); $dpi = $g.DpiX; $g.Dispose()
            "built: client $($form.ClientSize.Width)x$($form.ClientSize.Height), window $($form.Size.Width)x$($form.Size.Height) at $dpi dpi; controls: $(@($form.Controls).Count) on the form"
            "command: $($script:LeonidaUi.command.Text)"
            $form.Dispose()
            return
        }
        [void]$form.ShowDialog()
        $form.Dispose()
    } catch {
        if ($BuildOnly) { throw }
        Add-Type -AssemblyName System.Windows.Forms
        [void][System.Windows.Forms.MessageBox]::Show("The settings window failed: $($_.Exception.Message)", 'VIctory settings', 'OK', 'Error')
    }
}

if (-not $NoWindow) { Show-SettingsWindow -Path $File -Dir $PSScriptRoot -BuildOnly:$BuildOnly }
