# Development only. Run with PowerShell 7 on Windows x64.
[CmdletBinding()]
param([ValidateSet('inspect','status','check','demo','trace','doctor')][string]$Mode='check')
$ErrorActionPreference='Stop'
$repo=(Resolve-Path "$PSScriptRoot\..").Path
$root=Join-Path $env:LOCALAPPDATA 'PresSenseDev'
$bin=Join-Path $root 'local-x64'
$profilePath=Join-Path $root 'demo-profile'
$env:CARGO_TARGET_DIR=Join-Path $root 'target'
$env:CARGO_BUILD_JOBS='4'
$agent=Join-Path $bin 'pressense.exe'
$desktop=Join-Path $bin 'pressense-desktop.exe'
$timer=[Diagnostics.Stopwatch]::StartNew()
Push-Location $repo
try {
    if ($Mode -eq 'status') {
        # Read only the isolated build. Never expose arbitrary log contents or command lines.
        $log=Get-Item -LiteralPath "$bin\check.log" -ErrorAction SilentlyContinue
        $err=Get-Item -LiteralPath "$bin\check.err" -ErrorAction SilentlyContinue
        $result='unknown'
        if ($log -and $err -and !$log.LinkType -and !$err.LinkType -and $log.Length -le 256) {
            $expected='Desktop replay, presence ownership, native preset preview and input guards passed'
            if ($err.Length -eq 0 -and ([string](Get-Content -LiteralPath $log.FullName -Raw)).Trim() -ceq $expected) {
                $result='pass_marker'
            }
        }
        $instances=@(Get-Process -Name pressense-desktop -ErrorAction SilentlyContinue | Where-Object Path -eq $desktop)
        [ordered]@{
            desktop_present=(Test-Path -LiteralPath $desktop -PathType Leaf)
            agent_present=(Test-Path -LiteralPath $agent -PathType Leaf)
            dev_desktops=$instances.Count
            self_test_log=$result
            log_utc=if ($log) { $log.LastWriteTimeUtc.ToString('o') }
            stderr_bytes=if ($err) { $err.Length }
        } | ConvertTo-Json -Compress
        return
    }
    [IO.Directory]::CreateDirectory($bin) | Out-Null
    if (Get-Process -Name pressense-desktop -ErrorAction SilentlyContinue | Where-Object Path -eq $desktop) {
        throw 'Close the isolated demo first. Production instances are left running.'
    }
    $vswhere=Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    $vs=& $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$vs) { throw 'Visual Studio C++ build tools are required.' }
    Import-Module "$vs\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
    Enter-VsDevShell -VsInstallPath $vs -SkipAutomaticLocation -DevCmdArguments '-arch=x64 -host_arch=x64' | Out-Null
    $version=(Select-String -Path desktop/Cargo.toml -Pattern '^version = ' | Select-Object -First 1).Line.Split('"')[1]
    if ($version -notmatch '^[0-9a-z.-]+$') {throw 'Unexpected version'}
    $flags=@('/nologo','/std:c++20','/EHsc','/permissive-','/W4','/WX','/MT','/utf-8','/DUNICODE','/D_UNICODE','/DNOMINMAX','/DWIN32_LEAN_AND_MEAN','/D_WIN32_WINNT=0x0A00',"/FI$bin\version.h")
    [IO.File]::WriteAllText("$bin\version.h",('#define PRESSENSE_VERSION "'+$version+'"'))
    $headers=((Get-ChildItem src -Filter '*.hpp' | Sort-Object Name | Get-FileHash).Hash -join '')
    $key="$version|$headers|$flags|$env:VCToolsVersion|$env:WindowsSDKVersion"
    $objects=@()
    $compiled=0
    foreach ($name in 'main','presets','windows','camera_windows','presence','effects','display_groups','presence_actions','camera_presence') {
        $source="$repo\src\$name.cpp"
        $obj="$bin\$name.obj"
        $objects+=$obj
        $signature="$key|$((Get-FileHash $source).Hash)"
        if ((Test-Path $obj) -and (Test-Path "$obj.key") -and [IO.File]::ReadAllText("$obj.key") -eq $signature) {continue}
        & cl.exe @flags /c "/Fo$obj" $source
        if ($LASTEXITCODE) {throw "Compile failed for $name"}
        [IO.File]::WriteAllText("$obj.key",$signature)
        $compiled++
    }
    $linkKey=($objects | ForEach-Object { [IO.File]::ReadAllText("$_.key") }) -join '|'
    if ($compiled -or !(Test-Path $agent) -or !(Test-Path "$agent.key") -or [IO.File]::ReadAllText("$agent.key") -ne $linkKey) {
        & link.exe /nologo "/OUT:$agent" @objects user32.lib gdi32.lib wtsapi32.lib dxva2.lib shell32.lib
        if ($LASTEXITCODE) {throw 'Native link failed'}
        [IO.File]::WriteAllText("$agent.key",$linkKey)
    }
    cargo build --offline --locked --manifest-path desktop/Cargo.toml --quiet
    if ($LASTEXITCODE) {throw 'Desktop build failed'}
    Copy-Item "$env:CARGO_TARGET_DIR\debug\pressense-desktop.exe" $desktop
    $process=Start-Process -FilePath $desktop -ArgumentList ('--portable "'+$profilePath+'" --self-test') -PassThru -Wait -WindowStyle Hidden -RedirectStandardOutput "$bin/check.log" -RedirectStandardError "$bin/check.err"
    if ($process.ExitCode -ne 0) {throw 'Replay self-test failed. See check.err.'}
    [ordered]@{version=$version;compiled=$compiled;elapsed_ms=$timer.ElapsedMilliseconds;replay='passed'} | ConvertTo-Json -Compress
    switch ($Mode) {
        inspect {
            $info=[Diagnostics.ProcessStartInfo]::new($desktop,'--inspect-replay')
            $info.UseShellExecute=$false
            $info.CreateNoWindow=$true
            $info.RedirectStandardOutput=$true
            $child=[Diagnostics.Process]::Start($info)
            try {
                if (!$child.WaitForExit(15000)) { $child.Kill($true); throw 'Inspection timed out' }
                $child.StandardOutput.ReadToEnd()
                if ($child.ExitCode) {throw 'Inspection failed'}
            } finally { $child.Dispose() }
        }
        check {
            python -B tests/portable_smoke.py $bin
            if ($LASTEXITCODE) {throw 'Portable smoke failed'}
        }
        doctor {
            & $agent doctor tests/fixtures/fast.conf
            if ($LASTEXITCODE) {throw 'Doctor failed'}
        }
        trace {
            cargo test --offline --locked --manifest-path desktop/Cargo.toml --quiet dev_trace_
            if ($LASTEXITCODE) {throw 'Trace fixtures failed'}
            & $agent replay tests/fixtures/room.replay tests/fixtures/fast.conf --telemetry
            if ($LASTEXITCODE) {throw 'Replay failed'}
        }
        demo {
            Start-Process -FilePath $desktop -WorkingDirectory $bin -ArgumentList ('--portable "'+$profilePath+'" --demo')
        }
    }
} finally { Pop-Location }
