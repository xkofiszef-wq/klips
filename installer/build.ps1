# Makes target\Klips-Setup-<version>.exe. Needs Rust, NSIS and the ffmpeg from: winget install Gyan.FFmpeg
$ErrorActionPreference = 'Stop'
Set-Location "$PSScriptRoot\.."
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$PWD\target" }
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$ffmpeg = Split-Path (Split-Path (Get-Command ffmpeg).Source)
$nsis = @("${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $nsis) { throw 'NSIS is missing: winget install NSIS.NSIS' }

# The Visual C++ files go inside, and the paths of this computer stay out.
$env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$env:USERPROFILE=."
cargo build --release --target x86_64-pc-windows-msvc
if ($LASTEXITCODE) { throw 'cargo failed' }

New-Item -ItemType Directory -Force "$PWD\target" | Out-Null
$out = "$PWD\target\Klips-Setup-$version.exe"
& $nsis /V2 /WX /INPUTCHARSET UTF8 "/DOUT=$out" "/DVERSION=$version" "/DEXE=$target\x86_64-pc-windows-msvc\release\klips.exe" "/DFFMPEG=$ffmpeg" '/DGONE=Software\Microsoft\Windows\CurrentVersion\Uninstall\Klips' "$PSScriptRoot\klips.nsi"
if ($LASTEXITCODE) { throw 'NSIS failed' }
# Every installed Klips updates itself with this one, after publish.js signs it.
New-Item -ItemType Directory -Force "$PWD\target\release-$version" | Out-Null
Copy-Item "$target\x86_64-pc-windows-msvc\release\klips.exe" "$PWD\target\release-$version\klips-$version.exe"
Copy-Item $out "$PWD\target\release-$version\Klips-Setup.exe"
Get-Item $out | Select-Object Name, @{ Name = 'MB'; Expression = { [math]::Round($_.Length / 1MB, 1) } }
