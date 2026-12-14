# Exercise the real executable and setup helper without modifying the user's installation.
param(
    [Parameter(Mandatory)][string]$Binary,
    [string]$Scratch = [IO.Path]::GetTempPath()
)
$ErrorActionPreference = 'Stop'
$Binary = (Resolve-Path -LiteralPath $Binary).Path
$Scratch = (Resolve-Path -LiteralPath $Scratch).Path
$root = Join-Path $Scratch ('ZSDesk-modules-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($root)
$exe = Join-Path $root 'ZSDesk.exe'
Copy-Item -LiteralPath $Binary -Destination $exe
function Invoke-ModuleProbe([string[]]$Arguments, [int]$ExitCode = 0) {
    $start = [Diagnostics.ProcessStartInfo]::new($exe)
    $start.WorkingDirectory = $root
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    foreach ($word in $Arguments) { $start.ArgumentList.Add($word) }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit(15000)) { throw "Module probe timed out for $Arguments" }
        if ($process.ExitCode -ne $ExitCode) {
            throw "Expected $ExitCode, received $($process.ExitCode) for $Arguments. $($stderr.GetAwaiter().GetResult())"
        }
        return $stdout.GetAwaiter().GetResult()
    } finally { $process.Dispose() }
}
$ini = Join-Path $root 'zsdesk-modules.ini'
$manifest = Join-Path $root 'manifest.json'
try {
    $base = Invoke-ModuleProbe @('--build-info') | ConvertFrom-Json
    if ($base.edition -ne 'full') { throw 'Run this test with the full channel binary' }
    foreach ($bits in 1,2,3,5,7,9,11,13,15) {
        $null = Invoke-ModuleProbe @('--installer-stage-modules', $root, "$bits")
        $null = Invoke-ModuleProbe @('--installer-modules-status', $root) (32 + $bits)
        $info = Invoke-ModuleProbe @('--build-info') | ConvertFrom-Json
        if ($info.edition -ne 'full' -or $info.application_id -ne $base.application_id -or $info.profile -ne $base.profile -or
            $info.modules.core -ne [bool]($bits -band 1) -or $info.desktop_only -eq [bool]($bits -band 1) -or
            $info.desktop -ne [bool]($bits -band 2) -or $info.network -ne [bool]($bits -band 4) -or $info.themed -ne [bool]($bits -band 8)) {
            throw "Unexpected active modules for $bits"
        }
        $null = Invoke-ModuleProbe @('--installer-stage-modules', $root, '7') 1
        $null = Invoke-ModuleProbe @('--installer-modules-status', $root) (32 + $bits)
        Remove-Item -LiteralPath $ini
    }
    foreach ($invalid in 0,4,6,8,10,12,14,16,255) {
        $null = Invoke-ModuleProbe @('--installer-stage-modules', $root, "$invalid") 1
        if (Test-Path -LiteralPath $ini) { throw 'Invalid module selection was written' }
    }
    $legacy = @{standard=1; 'desktop-box'=2; desktop=3; network=5; full=7; themed=15}
    foreach ($entry in $legacy.GetEnumerator()) {
        @{product='ZSDesk'; edition=$entry.Key} | ConvertTo-Json | Set-Content -LiteralPath $manifest -Encoding utf8BOM
        $null = Invoke-ModuleProbe @('--installer-modules-status', $root) (32 + $entry.Value)
    }
    'Verified 9 component combinations, 9 rejected inputs and 6 legacy upgrades.'
} finally {
    foreach ($file in @($exe, $ini, $manifest)) {
        if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file }
    }
    [IO.Directory]::Delete($root, $false)
}
