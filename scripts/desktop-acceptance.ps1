param(
    [Parameter(Mandatory=$true)][string]$Cli,
    [Parameter(Mandatory=$true)][string]$InstallRoot,
    [Parameter(Mandatory=$true)][string]$OutDir,
    [Parameter(Mandatory=$true)][string]$WorkDir,
    [Parameter(Mandatory=$true)][string]$StageRoot,
    [string]$RetryScript = "",
    [int]$LifecycleRuns = 3
)

$ErrorActionPreference = 'Stop'
$env:TMP = $WorkDir
$env:TEMP = $WorkDir
if (-not $RetryScript) { $RetryScript = Join-Path $PSScriptRoot 'desktop-retry.mjs' }
New-Item -ItemType Directory -Force -Path $OutDir, $WorkDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
$WorkDir = (Resolve-Path -LiteralPath $WorkDir).Path
$InstallRoot = (Resolve-Path -LiteralPath $InstallRoot).Path
$StageRoot = (Resolve-Path -LiteralPath $StageRoot).Path
$Cli = (Resolve-Path -LiteralPath $Cli).Path

Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class F6DeskA {
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern uint MapVirtualKey(uint code, uint mapType);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    public struct RECT { public int L, T, R, B; }

    static bool HasTitle(IntPtr h) {
        var sb = new StringBuilder(256);
        GetWindowText(h, sb, 256);
        return sb.ToString().Contains("Factorio (Rust rewrite)");
    }
    public static IntPtr FindForPid(uint target) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint pid;
            GetWindowThreadProcessId(h, out pid);
            if (pid == target && IsWindowVisible(h) && HasTitle(h)) found = h;
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static IntPtr FindAny() {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            if (IsWindowVisible(h) && HasTitle(h)) found = h;
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static IntPtr[] FindAllAny() {
        var list = new System.Collections.Generic.List<IntPtr>();
        EnumWindows((h, l) => {
            if (HasTitle(h)) list.Add(h);
            return true;
        }, IntPtr.Zero);
        return list.ToArray();
    }
    public static uint PidOf(IntPtr h) { uint pid; GetWindowThreadProcessId(h, out pid); return pid; }
    public static string TitleOf(IntPtr h) { var sb = new StringBuilder(256); GetWindowText(h, sb, 256); return sb.ToString(); }
    public static void KeyDown(byte vk) { byte sc = (byte)MapVirtualKey(vk, 0); keybd_event(vk, sc, 0, UIntPtr.Zero); }
    public static void KeyUp(byte vk) { byte sc = (byte)MapVirtualKey(vk, 0); keybd_event(vk, sc, 2, UIntPtr.Zero); }
}
'@

$script:Checks = [System.Collections.Generic.List[object]]::new()
$script:Sessions = [System.Collections.Generic.List[object]]::new()
$script:Current = ''
$script:Processes = [System.Collections.Generic.List[object]]::new()
$script:CleanupProcesses = [System.Collections.Generic.List[object]]::new()

function Quote-Arg([string]$value) {
    if ($value -match '[\s"]') { return '"' + ($value -replace '"', '\"') + '"' }
    return $value
}
function Check([bool]$condition, [string]$message) {
    $script:Checks.Add([ordered]@{ session = $script:Current; pass = $condition; detail = $message })
    if (-not $condition) { Write-Output "FAIL [$($script:Current)] $message" }
}
function Read-Log([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return '' }
    try { return (Get-Content -LiteralPath $path -Raw -ErrorAction Stop) } catch { return '' }
}
function New-Session([string]$tag, [string]$fileName, [string]$arguments, [string]$reportPath) {
    $stdout = Join-Path $OutDir "$tag.stdout.log"
    $stderr = Join-Path $OutDir "$tag.stderr.log"
    Remove-Item -LiteralPath $stdout, $stderr, $reportPath -Force -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath $fileName -ArgumentList $arguments -WorkingDirectory $WorkDir `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr -WindowStyle Hidden -PassThru
    $session = [pscustomobject]@{
        tag = $tag
        process = $p
        report = $reportPath
        stdout = $stdout
        stderr = $stderr
        window = [IntPtr]::Zero
        anyPid = $false
        exitCode = $null
    }
    $script:CleanupProcesses.Add($session)
    return $session
}
function Start-Emulate([string]$tag) {
    $report = Join-Path $OutDir "$tag.json"
    $args = (@($Cli, 'emulate', '--path', $InstallRoot, '--report', $report) | ForEach-Object { Quote-Arg $_ }) -join ' '
    return New-Session $tag 'node' $args $report
}
function Find-SessionWindow($s) {
    if ($s.window -ne [IntPtr]::Zero -and [F6DeskA]::IsWindow($s.window)) { return $s.window }
    if ($s.anyPid) { $s.window = [F6DeskA]::FindAny() }
    else { $s.window = [F6DeskA]::FindForPid([uint32]$s.process.Id) }
    return $s.window
}
function Wait-Ready($s, [int]$TimeoutSec = 40, [bool]$NeedGpu = $true) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt $TimeoutSec) {
        if ($s.process.HasExited) { return $false }
        $h = Find-SessionWindow $s
        if ($h -ne [IntPtr]::Zero) {
            if (-not $NeedGpu) { return $true }
            if ((Read-Log $s.stdout) -match 'gpu_ready') { return $true }
        }
        Start-Sleep -Milliseconds 100
    }
    return $false
}
function Wait-SessionExit($s, [int]$TimeoutMs = 12000) {
    if ($s.process.HasExited) { $s.exitCode = $s.process.ExitCode; return $true }
    if ($s.window -ne [IntPtr]::Zero -and [F6DeskA]::IsWindow($s.window)) {
        [F6DeskA]::PostMessage($s.window, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    }
    if ($s.process.WaitForExit($TimeoutMs)) { $s.exitCode = $s.process.ExitCode; return $true }
    return $false
}
function Ensure-Focus([IntPtr]$h) {
    for ($i = 0; $i -lt 12; $i++) {
        if (-not [F6DeskA]::IsWindow($h)) { return $false }
        if ([F6DeskA]::IsIconic($h)) { [F6DeskA]::ShowWindow($h, 9) | Out-Null }
        # 即使 GetForegroundWindow 已是该窗口也显式激活一次，确保键盘焦点队列确实附着到窗口。
        [F6DeskA]::SetForegroundWindow($h) | Out-Null
        Start-Sleep -Milliseconds 150
        if ([F6DeskA]::GetForegroundWindow() -eq $h) {
            Start-Sleep -Milliseconds 150
            return $true
        }
        [F6DeskA]::ShowWindow($h, 9) | Out-Null
    }
    return ($false)
}
function Send-Tap([IntPtr]$h, [byte]$vk) {
    if (-not (Ensure-Focus $h)) { return $false }
    # 真实渲染在启动初期可能数帧才推进一次；按住足够长以确保至少一帧在前台且 OS 物理键按下。
    [F6DeskA]::KeyDown($vk)
    Start-Sleep -Milliseconds 450
    [F6DeskA]::KeyUp($vk)
    return $true
}
function Minimize-Window([IntPtr]$h) {
    [F6DeskA]::ShowWindow($h, 6) | Out-Null
    Start-Sleep -Milliseconds 500
    return ([F6DeskA]::IsIconic($h) -and ([F6DeskA]::GetForegroundWindow() -ne $h))
}
function Set-ClientSize([IntPtr]$h, [int]$clientW, [int]$clientH) {
    $cr = New-Object F6DeskA+RECT
    $wr = New-Object F6DeskA+RECT
    [F6DeskA]::GetClientRect($h, [ref]$cr) | Out-Null
    [F6DeskA]::GetWindowRect($h, [ref]$wr) | Out-Null
    $dw = ($wr.R - $wr.L) - ($cr.R - $cr.L)
    $dh = ($wr.B - $wr.T) - ($cr.B - $cr.T)
    [F6DeskA]::SetWindowPos($h, [IntPtr]::Zero, 0, 0, $clientW + $dw, $clientH + $dh, 0x0006) | Out-Null
}
function Read-Report([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) { return $null }
    return (Get-Content -LiteralPath $path -Raw | ConvertFrom-Json)
}
function Finish-Session($s, [bool]$expectExit = $true, [int]$expectedCode = 0) {
    $exited = Wait-SessionExit $s
    Check $exited "进程在等待时间内退出（tag=$($s.tag)）"
    if (-not $exited) {
        try { $s.process.Kill() } catch {}
        $child = if ($s.window -ne [IntPtr]::Zero) { [F6DeskA]::PidOf($s.window) } else { 0 }
        if ($child -gt 0) { try { Stop-Process -Id $child -Force -ErrorAction SilentlyContinue } catch {} }
    } else {
        $s.exitCode = $s.process.ExitCode
        Check ($s.exitCode -eq $expectedCode) "退出码应为 $expectedCode，实际 $($s.exitCode)"
    }
    $report = Read-Report $s.report
    $script:Sessions.Add([ordered]@{
        tag = $s.tag; exitCode = $s.exitCode; report = $report
        reportPath = $s.report; stdout = $s.stdout; stderr = $s.stderr
        windowTitle = $(if ($s.window -ne [IntPtr]::Zero) { [F6DeskA]::TitleOf($s.window) } else { $null })
    })
    return $report
}
function Snapshot-Install([string]$root) {
    $rootItem = Get-Item -LiteralPath $root -Force
    $lines = [System.Collections.Generic.List[string]]::new()
    $files = 0; [long]$bytes = 0
    $items = Get-ChildItem -LiteralPath $root -Recurse -Force -ErrorAction Stop
    foreach ($item in $items) {
        $rel = [IO.Path]::GetRelativePath($root, $item.FullName)
        $isDir = [bool]$item.PSIsContainer
        if ($isDir) {
            $len = 0
        } else {
            $len = [long]$item.Length
            $files++
        }
        $bytes += $len
        $lines.Add("$rel|$isDir|$len|$($item.LastWriteTimeUtc.Ticks)")
    }
    $lines.Sort([StringComparer]::Ordinal)
    $joined = $lines -join "`n"
    $sha = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($joined))).ToLowerInvariant()
    return [ordered]@{
        root = $root
        entryCount = $items.Count
        fileCount = $files
        totalBytes = $bytes
        rootMtimeUtc = $rootItem.LastWriteTimeUtc.ToString('o')
        treeSha256 = $sha
    }
}
function New-Fixture([string]$name, [string]$baseVersion, [string]$baseLua, [bool]$withData = $true) {
    $root = Join-Path $WorkDir "fixture-$name"
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    if ($withData) {
        New-Item -ItemType Directory -Force -Path (Join-Path $root 'data\core'), (Join-Path $root 'data\base'), (Join-Path $root 'bin\x64') | Out-Null
        Set-Content -LiteralPath (Join-Path $root 'data\core\info.json') -Value '{"name":"core","version":"2.0.0"}' -Encoding utf8NoBOM
        Set-Content -LiteralPath (Join-Path $root 'data\core\data.lua') -Value '' -Encoding utf8NoBOM
        Set-Content -LiteralPath (Join-Path $root 'data\base\data.lua') -Value $baseLua -Encoding utf8NoBOM
        Set-Content -LiteralPath (Join-Path $root 'data\base\info.json') -Value ('{"name":"base","version":"' + $baseVersion + '"}') -Encoding utf8NoBOM
        Set-Content -LiteralPath (Join-Path $root 'bin\x64\factorio.exe') -Value 'stub' -Encoding ascii
    }
    return $root
}
function Invoke-Cli([string]$caseName, [string[]]$cliArgs, [string]$fileName = 'node', [bool]$viaCmd = $false, [string[]]$extraArgs = @()) {
    $stdout = Join-Path $OutDir "cli-$caseName.stdout.log"
    $stderr = Join-Path $OutDir "cli-$caseName.stderr.log"
    Remove-Item -LiteralPath $stdout, $stderr -Force -ErrorAction SilentlyContinue
    $argsText = ''
    if ($viaCmd) {
        $inner = (@($cliArgs) | ForEach-Object { Quote-Arg $_ }) -join ' '
        $argsText = '/d /c ""' + $fileName + '" ' + $inner + '"'
        $exe = 'cmd.exe'
    } else {
        $all = @($Cli) + $cliArgs
        $argsText = ($all | ForEach-Object { Quote-Arg $_ }) -join ' '
        $exe = $fileName
    }
    $p = Start-Process -FilePath $exe -ArgumentList $argsText -WorkingDirectory $WorkDir `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr -WindowStyle Hidden -PassThru
    if (-not $p.WaitForExit(20000)) { try { $p.Kill() } catch {}; Write-Output "CLI [$caseName] TIMEOUT" }
    $result = [ordered]@{
        case = $caseName; exitCode = $p.ExitCode; args = $cliArgs
        stdout = Read-Log $stdout; stderr = Read-Log $stderr
        stdoutPath = $stdout; stderrPath = $stderr
    }
    $script:CliCases.Add($result)
    return $result
}
$script:CliCases = [System.Collections.Generic.List[object]]::new()

$summaryPath = Join-Path $OutDir 'desktop-sessions.json'
try {
    # 1. 真实安装只读快照（前后对比）
    $script:Current = 'readonly-snapshot'
    $before = Snapshot-Install $InstallRoot
    Write-Output "readonly snapshot before: entries=$($before.entryCount) files=$($before.fileCount) bytes=$($before.totalBytes)"

    # 2. 独立暂存安装公开 CLI（cmd / PowerShell 垫片 + info 身份）
    $script:Current = 'stage-install'
    $cmdShim = Join-Path $StageRoot 'node_modules\.bin\factorio.cmd'
    $psShim = Join-Path $StageRoot 'node_modules\.bin\factorio.ps1'
    Check (Test-Path -LiteralPath $cmdShim) '暂存安装存在 node_modules/.bin/factorio.cmd'
    Check (Test-Path -LiteralPath $psShim) '暂存安装存在 node_modules/.bin/factorio.ps1'
    $cmdInfo = Invoke-Cli 'stage-cmd-info' @('info', '--json') $cmdShim $true
    Check ($cmdInfo.exitCode -eq 0) "cmd 垫片 info 退出码 0，实际 $($cmdInfo.exitCode)"
    $cmdInfoJson = $null
    try { $cmdInfoJson = $cmdInfo.stdout | ConvertFrom-Json } catch {}
    Check ($null -ne $cmdInfoJson -and $cmdInfoJson.loaded -eq $true) 'cmd 垫片 info 报告 loaded=true'
    if ($cmdInfoJson) {
        $real = [string]$cmdInfoJson.realPath
        Check ($real.StartsWith($StageRoot, [StringComparison]::OrdinalIgnoreCase)) "加载路径位于独立暂存目录（$real）"
        Check ($cmdInfoJson.sha256 -eq $cmdInfoJson.buildInfo.sha256) 'info sha256 与 build-info 一致'
        Check ($cmdInfoJson.triple -eq 'win32-x64-msvc' -and $cmdInfoJson.platform -eq 'win32' -and $cmdInfoJson.arch -eq 'x64') 'info 平台/triple 与宿主匹配'
        Check ($cmdInfoJson.napiVersion -eq '10') 'info NAPI 版本 10'
    }
    $psOut = Join-Path $OutDir 'cli-stage-ps-info.stdout.log'
    $psErr = Join-Path $OutDir 'cli-stage-ps-info.stderr.log'
    Remove-Item -LiteralPath $psOut, $psErr -Force -ErrorAction SilentlyContinue
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = (Get-Command pwsh).Source
    $psi.Arguments = '-NoProfile -File "' + $psShim + '" info --json'
    $psi.WorkingDirectory = $WorkDir
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psProc = [Diagnostics.Process]::Start($psi)
    $psStdout = $psProc.StandardOutput.ReadToEnd()
    $psStderr = $psProc.StandardError.ReadToEnd()
    $psProc.WaitForExit(20000) | Out-Null
    Set-Content -LiteralPath $psOut -Value $psStdout -Encoding utf8NoBOM
    Set-Content -LiteralPath $psErr -Value $psStderr -Encoding utf8NoBOM
    $script:CliCases.Add([ordered]@{ case='stage-ps-info'; exitCode=$psProc.ExitCode; args=@('info','--json'); stdout=$psStdout; stderr=$psStderr; stdoutPath=$psOut; stderrPath=$psErr })
    Check ($psProc.ExitCode -eq 0) "PowerShell 垫片 info 退出码 0，实际 $($psProc.ExitCode)"
    $psJson = $null
    try { $psJson = $psStdout | ConvertFrom-Json } catch {}
    Check ($null -ne $psJson -and $psJson.loaded -eq $true -and ([string]$psJson.realPath).StartsWith($StageRoot, [StringComparison]::OrdinalIgnoreCase)) 'PowerShell 垫片加载独立暂存二进制'

    # 3. 错误安装/非法参数 CLI 阶段与退出码
    $missing = Join-Path $WorkDir 'does-not-exist-install'
    $empty = New-Fixture 'empty' '' '' $false
    $broken = New-Fixture 'broken-lua' '2.1.28' 'this is not valid lua !!!'
    $oldver = New-Fixture 'old-version' '1.1.0' ''

    $c1 = Invoke-Cli 'validate-missing' @('validate', '--path', $missing)
    Check ($c1.exitCode -eq 1 -and ($c1.stdout + $c1.stderr) -match 'INSTALL_NOT_FOUND') 'validate 缺目录：退出 1 + INSTALL_NOT_FOUND'
    $c2 = Invoke-Cli 'validate-empty' @('validate', '--path', $empty)
    Check ($c2.exitCode -eq 1 -and ($c2.stdout + $c2.stderr) -match 'INSTALL_DATA_MISSING') 'validate 空目录：退出 1 + INSTALL_DATA_MISSING'
    $c3 = Invoke-Cli 'validate-old-version' @('validate', '--path', $oldver)
    Check ($c3.exitCode -eq 1 -and ($c3.stdout + $c3.stderr) -match 'INSTALL_VERSION_UNSUPPORTED') 'validate 1.x 安装：退出 1 + INSTALL_VERSION_UNSUPPORTED'
    $c4 = Invoke-Cli 'validate-report-rejected' @('validate', '--path', $InstallRoot, '--report', (Join-Path $WorkDir 'nope.json'))
    Check ($c4.exitCode -eq 2) "validate 不支持 --report：退出 2，实际 $($c4.exitCode)"
    $c5 = Invoke-Cli 'unpack-report-rejected' @('unpack', '--path', $InstallRoot, '--out', (Join-Path $WorkDir 'unpack-out'), '--report', (Join-Path $WorkDir 'nope.json'))
    Check ($c5.exitCode -eq 2) "unpack 不支持 --report：退出 2，实际 $($c5.exitCode)"
    $c6 = Invoke-Cli 'extract-report-rejected' @('extract', '--path', $InstallRoot, '--out', (Join-Path $WorkDir 'extract-out'), '--report', (Join-Path $WorkDir 'nope.json'))
    Check ($c6.exitCode -eq 2) "extract 不支持 --report：退出 2，实际 $($c6.exitCode)"
    $c7 = Invoke-Cli 'unknown-command' @('definitely-not-a-command')
    Check ($c7.exitCode -eq 2) "未知子命令：退出 2，实际 $($c7.exitCode)"
    $c8 = Invoke-Cli 'report-missing-value' @('emulate', '--path', $InstallRoot, '--report')
    Check ($c8.exitCode -eq 2) "--report 缺值：退出 2，实际 $($c8.exitCode)"
    $c9 = Invoke-Cli 'cmd-shim-missing-install' @('validate', '--path', $missing) $cmdShim $true
    Check ($c9.exitCode -eq 1) "cmd 垫片透传失败退出码 1，实际 $($c9.exitCode)"

    $rValidate = Join-Path $OutDir 'cli-emulate-missing-report.json'
    Remove-Item -LiteralPath $rValidate -Force -ErrorAction SilentlyContinue
    $c10 = Invoke-Cli 'emulate-missing' @('emulate', '--path', $missing, '--report', $rValidate)
    $jv = Read-Report $rValidate
    Check ($c10.exitCode -eq 1) "emulate 缺目录：退出 1，实际 $($c10.exitCode)"
    Check ($null -ne $jv -and $jv.status -eq 'failed' -and $jv.stage -eq 'validate' -and ([string]$jv.error) -match 'INSTALL_NOT_FOUND') 'emulate 校验失败写出 validate 阶段报告'
    Check (($c10.stdout + $c10.stderr) -match 'emulate 失败') 'emulate 校验失败打印阶段错误'

    $rData = Join-Path $OutDir 'cli-emulate-data-stage-report.json'
    Remove-Item -LiteralPath $rData -Force -ErrorAction SilentlyContinue
    $c11 = Invoke-Cli 'emulate-broken-lua' @('emulate', '--path', $broken, '--report', $rData)
    $jd = Read-Report $rData
    Check ($c11.exitCode -eq 1) "emulate 数据阶段失败：退出 1，实际 $($c11.exitCode)"
    Check ($null -ne $jd -and $jd.status -eq 'failed' -and $jd.stage -eq 'data_stage' -and $jd.frames -eq 0 -and ([string]$jd.error).Length -gt 0) 'emulate 数据阶段失败写出 data_stage 报告且 frames=0'
    Write-Output "data-stage failure error: $($jd.error)"

    # 4. 桌面真实窗口：输入一次消费 + 失焦门控 + 恢复
    $script:Current = 'desktop-input-focus'
    $s = Start-Emulate 'desktop-input-focus'
    try {
        $ready = Wait-Ready $s
        Check $ready 'GPU 就绪且窗口出现'
        if ($ready) {
            Start-Sleep -Milliseconds 900
            $h = $s.window
            $f1 = Send-Tap $h 0x52
            Check $f1 '前台确认后发送 R'
            Start-Sleep -Milliseconds 500
            $f2 = Send-Tap $h 0x20
            Check $f2 '前台确认后发送 Space'
            Start-Sleep -Milliseconds 500
            $f3 = Send-Tap $h 0x51
            Check $f3 '前台确认后发送 Q'
            Start-Sleep -Milliseconds 500
            $min = Minimize-Window $h
            Check $min '窗口最小化并失去前台'
            if ($min) {
                [F6DeskA]::PostMessage($h, 0x0100, [IntPtr]0x52, [IntPtr]::Zero) | Out-Null
                Start-Sleep -Milliseconds 100
                [F6DeskA]::PostMessage($h, 0x0101, [IntPtr]0x52, [IntPtr]::Zero) | Out-Null
                Start-Sleep -Milliseconds 350
            }
            $refocus = Ensure-Focus $h
            Check $refocus '恢复最小化后重新获得前台'
            Start-Sleep -Milliseconds 700
            if ($refocus) {
                $f4 = Send-Tap $h 0x52
                Check $f4 '恢复前台后发送 R'
                Start-Sleep -Milliseconds 600
            }
        }
    } finally {
        $rep = Finish-Session $s 0
    }
    if ($rep) {
        Check ($rep.status -eq 'completed' -and $rep.frames -gt 0) '输入/焦点会话 completed 且产生帧'
        Check ($rep.background_frames -gt 0 -and $rep.focus_losses -ge 1 -and $rep.focus_gains -ge 1) '记录失焦/恢复帧与切换次数'
        Check ($rep.actions.recenter -eq 1) "R 恰好消费 1 次（实际 $($rep.actions.recenter)）"
        Check ($rep.actions.toggle_pause -eq 1) "Space 恰好消费 1 次（实际 $($rep.actions.toggle_pause)）"
        Check ($rep.actions.rotate -eq 2) "两次聚焦 R 共消费 2 次（实际 $($rep.actions.rotate)）"
        Check ($rep.error -eq $null) '无桌面错误'
    }

    # 5. 按住 D 平移 -> 最小化 -> 失焦抬起 -> 恢复后不得继续平移
    $script:Current = 'desktop-held-pan'
    $s = Start-Emulate 'desktop-held-pan'
    try {
        $ready = Wait-Ready $s
        Check $ready 'GPU 就绪且窗口出现'
        if ($ready) {
            Start-Sleep -Milliseconds 800
            $h = $s.window
            if (Ensure-Focus $h) {
                [F6DeskA]::KeyDown(0x44)
                Start-Sleep -Milliseconds 400
                $min = Minimize-Window $h
                Check $min '按住 D 时最小化失焦'
                if ($min) {
                    [F6DeskA]::KeyUp(0x44)
                    Start-Sleep -Milliseconds 400
                } else {
                    [F6DeskA]::KeyUp(0x44)
                }
                $refocus = Ensure-Focus $h
                Check $refocus '按住平移键失焦后恢复前台'
                Start-Sleep -Milliseconds 1300
            } else {
                Check $false '无法聚焦窗口进行按住平移测试'
            }
        }
    } finally {
        $rep = Finish-Session $s 0
    }
    if ($rep) {
        Check ($rep.status -eq 'completed' -and $rep.frames -gt 0) '按住平移会话 completed'
        Check ($rep.background_frames -gt 0 -and $rep.focus_losses -ge 1 -and $rep.focus_gains -ge 1) '按住平移失焦/恢复被记录'
        $threshold = [Math]::Max(30, [int]($rep.foreground_frames * 0.6))
        Check ($rep.pan.active_frames -gt 0 -and $rep.pan.active_frames -lt $threshold) "平移仅发生在前台按住期间（active=$($rep.pan.active_frames) < $threshold, fg=$($rep.foreground_frames), bg=$($rep.background_frames)）"
        Check (($null -ne $rep.pan.start_x) -and ($rep.pan.start_x -ne $rep.pan.end_x -or $rep.pan.start_y -ne $rep.pan.end_y)) '相机位置发生真实平移'
    }

    # 6. 窗口尺寸变化 + DPI 记录
    $script:Current = 'desktop-resize-dpi'
    $s = Start-Emulate 'desktop-resize-dpi'
    $osInfo = [ordered]@{}
    try {
        $ready = Wait-Ready $s
        Check $ready 'GPU 就绪且窗口出现'
        if ($ready) {
            Start-Sleep -Milliseconds 800
            $h = $s.window
            $osDpi = [F6DeskA]::GetDpiForWindow($h)
            $cr = New-Object F6DeskA+RECT
            [F6DeskA]::GetClientRect($h, [ref]$cr) | Out-Null
            $osInfo.dpi = $osDpi
            $osInfo.client0 = @(($cr.R - $cr.L), ($cr.B - $cr.T))
            $osInfo.title = [F6DeskA]::TitleOf($h)
            Set-ClientSize $h 960 540
            Start-Sleep -Milliseconds 900
            [F6DeskA]::GetClientRect($h, [ref]$cr) | Out-Null
            $osInfo.client1 = @(($cr.R - $cr.L), ($cr.B - $cr.T))
            Set-ClientSize $h 1280 700
            Start-Sleep -Milliseconds 900
            [F6DeskA]::GetClientRect($h, [ref]$cr) | Out-Null
            $osInfo.client2 = @(($cr.R - $cr.L), ($cr.B - $cr.T))
        }
    } finally {
        $rep = Finish-Session $s 0
    }
    if ($rep) {
        Check ($rep.status -eq 'completed' -and $rep.frames -gt 0) '窗口变化会话 completed'
        Check ($rep.size_change_count -ge 2) "尺寸变化计数 >=2（实际 $($rep.size_change_count)）"
        Check (@($rep.viewport_changes).Count -ge 3) "viewport_changes >=3（实际 $(@($rep.viewport_changes).Count)）"
        Check ($rep.first_frame.w -ne $rep.last_frame.w -or $rep.first_frame.h -ne $rep.last_frame.h) '首末帧视口尺寸不同'
        Check ($rep.first_frame.dpi_scale -gt 0 -and $rep.first_frame.dpi_scale -eq $rep.last_frame.dpi_scale) '同显示器 DPI 比例稳定且 >0'
        Check ($rep.last_frame.w -eq $osInfo.client2[0] -or $rep.last_frame.w -gt 0) '末帧视口宽度为正'
    }

    # 7. 启动失败（窗口出现后 GPU ready 前关闭）状态与退出码
    $script:Current = 'desktop-startup-failure'
    $s = Start-Emulate 'desktop-startup-failure'
    try {
        $win = Wait-Ready $s 30 $false
        Check $win '启动失败用例在窗口出现时立即捕获'
        if ($win) {
            $h = $s.window
            [F6DeskA]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        }
    } finally {
        $rep = Finish-Session $s $true 1
    }
    if ($rep) {
        Check ($rep.status -eq 'failed' -and $rep.frames -eq 0) '首帧前关闭 → failed 且 frames=0'
        Check ($rep.stage -eq 'desktop' -and ([string]$rep.error) -match 'DESKTOP_STARTUP_FAILED') '启动失败报告包含 DESKTOP_STARTUP_FAILED'
    }
    $cliFailureLog = Read-Log $s.stderr
    Check ($cliFailureLog -match 'emulate 失败|DESKTOP_STARTUP_FAILED' -or (Read-Log $s.stdout) -match 'DESKTOP_STARTUP_FAILED') '启动失败 CLI 输出错误信息'

    # 8. 同一宿主失败后重试
    $script:Current = 'desktop-retry-same-host'
    $retryResult = Join-Path $OutDir 'desktop-retry-result.json'
    $retryArgs = (@($RetryScript, '--package', (Join-Path $StageRoot 'node_modules\@game-gpt\factorio\dist\index.js'),
        '--install', $InstallRoot, '--bad', $missing, '--result', $retryResult) | ForEach-Object { Quote-Arg $_ }) -join ' '
    $s = New-Session 'desktop-retry' 'node' $retryArgs $retryResult
    $s.anyPid = $true
    try {
        $ready = Wait-Ready $s 45 $true
        Check $ready '失败后重试在真实窗口 GPU 就绪'
        if ($ready) {
            Start-Sleep -Milliseconds 900
            $h = $s.window
            [F6DeskA]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        }
    } finally {
        Finish-Session $s 0 | Out-Null
    }
    $rj = Read-Report $retryResult
    if ($rj) {
        Check ($rj.initial.status -eq 'idle') '初始会话 idle'
        Check ($rj.afterFailure.status -eq 'failed' -and ([string]$rj.afterFailure.error) -match 'INSTALL_NOT_FOUND' -and $null -eq $rj.afterFailure.prototypeCount) '失败后状态 failed、无旧计数'
        Check ($rj.afterRetry.status -eq 'completed' -and $rj.afterRetry.prototypes -gt 0 -and $rj.afterRetry.error -eq $null) "同宿主重试成功且计数来自本次（$($rj.afterRetry.prototypes)）"
    } else {
        Check $false '写入重试结果 JSON'
    }

    # 9. 连续三次启动-关闭-重启（其中第一轮经过公开 cmd 垫片）
    for ($i = 1; $i -le $LifecycleRuns; $i++) {
        $script:Current = "desktop-lifecycle-$i"
        $beforeResidual = [F6DeskA]::FindAllAny()
        foreach ($w in $beforeResidual) {
            if ([F6DeskA]::IsWindowVisible($w)) { Check $false "轮次开始前无残留窗口：$([F6DeskA]::TitleOf($w))" }
        }
        if ($i -eq 1) {
            $reportPath = Join-Path $OutDir "desktop-lifecycle-$i.json"
            $innerArgs = 'emulate --path "' + $InstallRoot + '" --report "' + $reportPath + '"'
            $cmdArgs = '/d /c ""' + $cmdShim + '" ' + $innerArgs + '"'
            $s = New-Session "desktop-lifecycle-$i" 'cmd.exe' $cmdArgs $reportPath
            $s.anyPid = $true
        } else {
            $s = Start-Emulate "desktop-lifecycle-$i"
        }
        $wp = 0
        try {
            $ready = Wait-Ready $s 45 $true
            Check $ready "第 $i 轮窗口/Gpu就绪"
            if ($ready) {
                Start-Sleep -Milliseconds 800
                $h = $s.window
                $wp = [F6DeskA]::PidOf($h)
                Check ($wp -gt 0) "第 $i 轮窗口归属进程存在（pid=$wp）"
                [F6DeskA]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
            }
        } finally {
            $rep = Finish-Session $s 0
        }
        if ($rep) {
            Check ($rep.status -eq 'completed' -and $rep.frames -gt 0 -and $rep.focus_losses -eq 0) "第 $i 轮正常 completed、frames=$($rep.frames)、无异常焦点切换"
        }
        Start-Sleep -Milliseconds 400
        try { Get-Process -Id $wp -ErrorAction Stop | Out-Null; Check $false "第 $i 轮窗口进程已退出 pid=$wp" } catch { Check $true "第 $i 轮窗口进程已退出 pid=$wp" }
        $afterResidual = [F6DeskA]::FindAllAny()
        Check (@($afterResidual).Count -eq 0) "第 $i 轮关闭后 OS 无残留 Factorio 窗口（实际 $(@($afterResidual).Count)）"
    }

    # 10. OS 级残留进程检查 + 真实安装只读快照
    $script:Current = 'os-residual'
    $leftover = @(Get-CimInstance Win32_Process | Where-Object {
        $_.Name -eq 'node.exe' -and $_.CommandLine -and
        ($_.CommandLine -like "*$StageRoot*" -or $_.CommandLine -like "*$Cli*" -or $_.CommandLine -like '*desktop-retry.mjs*')
    })
    Check ($leftover.Count -eq 0) "OS 无使用独立安装/CLI 的残留 node 进程（实际 $($leftover.Count)）"
    $leftWindows = @([F6DeskA]::FindAllAny())
    Check ($leftWindows.Count -eq 0) "OS 无 Factorio (Rust rewrite) 残留窗口（实际 $($leftWindows.Count)）"

    $script:Current = 'readonly-snapshot'
    $after = Snapshot-Install $InstallRoot
    Check ($before.treeSha256 -eq $after.treeSha256 -and $before.fileCount -eq $after.fileCount -and $before.totalBytes -eq $after.totalBytes -and $before.rootMtimeUtc -eq $after.rootMtimeUtc) '真实安装目录只读：前后元数据树摘要完全一致'
} catch {
    Check $false "未捕获异常：$($_.Exception.Message) @ $($_.InvocationInfo.PositionMessage)"
} finally {
    foreach ($entry in $script:CleanupProcesses) {
        try {
            if ($entry.process -and -not $entry.process.HasExited) {
                if ($entry.window -ne [IntPtr]::Zero -and [F6DeskA]::IsWindow($entry.window)) {
                    [F6DeskA]::PostMessage($entry.window, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
                    [void]$entry.process.WaitForExit(3000)
                }
                if (-not $entry.process.HasExited) { $entry.process.Kill() }
            }
        } catch {}
    }
    $failed = @($script:Checks | Where-Object { -not $_.pass })
    $summary = [ordered]@{
        schema = 'factorio.desktop.acceptance/v1'
        cli = $Cli
        stageRoot = $StageRoot
        installRoot = $InstallRoot
        generatedAtUtc = [DateTime]::UtcNow.ToString('o')
        readonlyBefore = $before
        readonlyAfter = $after
        osInfo = $osInfo
        checks = $script:Checks
        sessions = $script:Sessions
        cliCases = $script:CliCases
        passed = @($script:Checks | Where-Object { $_.pass }).Count
        failed = $failed.Count
        ok = ($failed.Count -eq 0)
    }
    $summary | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $summaryPath -Encoding utf8NoBOM
    Write-Output "F6 acceptance checks: passed=$($summary.passed) failed=$($summary.failed) ok=$($summary.ok)"
    if (-not $summary.ok) {
        $failed | ForEach-Object { Write-Output "  FAILED: $($_.session): $($_.detail)" }
        exit 1
    }
    exit 0
}