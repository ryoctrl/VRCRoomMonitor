# Builds the Tailscale helper program (sidecar/tsnet, Go) into sidecar/tsnet/bin/.
# `pnpm tauri build --config src-tauri/tauri.sidecar.conf.json` ships it next to the app's exe
# (Tauri's externalBin needs the target triple in the file name); a debug build of the app finds it here.
# Requires Go (the version in sidecar/tsnet/go.mod).
# Comments stay in ASCII because Windows PowerShell 5.1 misreads UTF-8 files without a BOM.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$dir = Join-Path $root "sidecar/tsnet"
$out = Join-Path $dir "bin/VRChatRoomMonitor-Tailscale-x86_64-pc-windows-msvc.exe"

$env:CGO_ENABLED = "0"
$env:GOOS = "windows"
$env:GOARCH = "amd64"
Push-Location $dir
try {
    # Windows refuses to overwrite a running exe (the app starts it while "use from the phone" is on).
    if (Test-Path $out) {
        try { Remove-Item $out -ErrorAction Stop }
        catch { throw "$out is in use. Quit VRChat Room Monitor (or turn off remote access) and run again." }
    }
    go build -trimpath "-ldflags=-s -w" -o $out .
    if ($LASTEXITCODE -ne 0) { throw "go build failed" }
    Write-Output "built $out"
}
finally {
    Pop-Location
}
