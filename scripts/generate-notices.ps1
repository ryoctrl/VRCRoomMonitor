# Generates the list of third-party licenses shown from the app's "License" link.
# Requires: cargo install cargo-about --version 0.9.3 --locked --features cli
# Also lists the Go modules of the Tailscale sidecar, so Go must be on PATH.
# Comments stay in ASCII because Windows PowerShell 5.1 misreads UTF-8 files without a BOM.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot

function ConvertTo-Html([string]$text) {
    return [Net.WebUtility]::HtmlEncode($text)
}

# Text of the license files in a folder (LICENSE, COPYING, NOTICE and similar).
function Read-LicenseFiles([string]$dir) {
    Get-ChildItem -File $dir |
        Where-Object { $_.Name -match '^(licen[cs]e|copying|notice|patents)([-._].*)?$' } |
        Sort-Object Name |
        ForEach-Object { (Get-Content $_.FullName -Raw -Encoding UTF8).Trim() }
}

# The Go modules linked into the sidecar for Windows, and the Go runtime.
function Get-GoNotices {
    $sidecar = Join-Path $root "sidecar/tsnet"
    $saved = @{ GOOS = $env:GOOS; GOARCH = $env:GOARCH; CGO_ENABLED = $env:CGO_ENABLED }
    try {
        # The same settings as scripts/build-sidecar.ps1
        $env:GOOS = "windows"
        $env:GOARCH = "amd64"
        $env:CGO_ENABLED = "0"
        $lines = go -C $sidecar list -deps -f '{{with .Module}}{{if not .Main}}{{.Path}}|{{.Version}}|{{.Dir}}{{end}}{{end}}' .
        if ($LASTEXITCODE -ne 0) { throw "go list failed" }
    }
    finally {
        foreach ($name in $saved.Keys) { Set-Item "env:$name" $saved[$name] }
    }
    $modules = $lines | Where-Object { $_ } | Sort-Object -Unique
    $html = [Text.StringBuilder]::new()
    [void]$html.AppendLine("    <h2>Tailscale sidecar (Go modules)</h2>")
    foreach ($line in $modules) {
        $path, $version, $dir = $line.Split("|")
        $texts = @(Read-LicenseFiles $dir)
        if ($texts.Count -eq 0) { throw "no license file in Go module $path" }
        [void]$html.AppendLine("    <h3>$(ConvertTo-Html "$path $version")</h3>")
        foreach ($text in $texts) {
            [void]$html.AppendLine("    <pre>$(ConvertTo-Html $text)</pre>")
        }
    }
    $goroot = (go env GOROOT).Trim()
    $goversion = (go env GOVERSION).Trim()
    [void]$html.AppendLine("    <h3>$(ConvertTo-Html "Go $goversion (runtime and standard library)")</h3>")
    [void]$html.AppendLine("    <pre>$(ConvertTo-Html (Get-Content (Join-Path $goroot "LICENSE") -Raw -Encoding UTF8).Trim())</pre>")
    return $html.ToString()
}

Push-Location $root
try {
    New-Item -ItemType Directory -Force public | Out-Null
    $output = "public/third-party-notices.html"
    cargo about generate `
        --manifest-path src-tauri/Cargo.toml `
        --config packaging/about.toml `
        --output-file $output `
        packaging/about.hbs
    if ($LASTEXITCODE -ne 0) { throw "cargo about failed" }

    $html = [IO.File]::ReadAllText((Join-Path $root $output))
    $marker = "  </body>"
    if (-not $html.Contains($marker)) { throw "the end of the body was not found in $output" }
    $html = $html.Replace($marker, (Get-GoNotices) + $marker)
    [IO.File]::WriteAllText((Join-Path $root $output), $html, [Text.UTF8Encoding]::new($false))
}
finally {
    Pop-Location
}
