# Builds mac larp and its installer: dist\mac-larp-setup-VERSION.exe
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$dist = Join-Path (Get-Location) 'dist'
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path (Get-Location) 'target' }
$target = [IO.Path]::GetFullPath($target)
$parts = Join-Path $target 'installer-parts'
New-Item -ItemType Directory -Force $dist, $parts | Out-Null

function Invoke-Step([string]$what, [scriptblock]$do) {
    Write-Host $what
    & $do
    if ($LASTEXITCODE -ne 0) { throw "$what failed" }
}

# The programs would otherwise carry the folders of whoever builds them, and so their name.
$root = (Get-Location).Path
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
$flags = @('-C', 'target-feature=+crt-static')
foreach ($p in @($env:USERPROFILE, 'home'), @($rustup, 'rustup'), @($cargo, 'cargo'), @($target, 'target'), @($root, 'maclarp')) {
    $flags += "--remap-path-prefix=$($p[0])=$($p[1])"
}
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f

$names = 'MACLARP_APP', 'MACLARP_UNINSTALL', 'MACLARP_LICENSES'
$names | ForEach-Object { Remove-Item "env:$_" -ErrorAction SilentlyContinue }
Invoke-Step 'The app' { cargo build --release --locked -p maclarp }
Invoke-Step 'The uninstaller' { cargo build --release --locked -p maclarp-setup --bin uninstall }
Invoke-Step 'The licenses' { python -I tools\licenses.py "$parts\LICENSES.txt" }
# Copies, because the next build may write these files again.
Copy-Item "$target\release\maclarp.exe", "$target\release\uninstall.exe" $parts -Force
$env:MACLARP_APP = "$parts\maclarp.exe"
$env:MACLARP_UNINSTALL = "$parts\uninstall.exe"
$env:MACLARP_LICENSES = "$parts\LICENSES.txt"
try {
    Invoke-Step 'The installer' { cargo build --release --locked -p maclarp-setup --bin maclarp-setup }
} finally {
    $names + 'CARGO_ENCODED_RUSTFLAGS' | ForEach-Object { Remove-Item "env:$_" -ErrorAction SilentlyContinue }
}
$bytes = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes("$target\release\maclarp-setup.exe"))
if ($bytes.IndexOf($env:USERPROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
    throw "The installer contains the path $env:USERPROFILE"
}
$version = (Get-Item "$parts\maclarp.exe").VersionInfo.ProductVersion
$setup = Join-Path $dist "mac-larp-setup-$version.exe"
Copy-Item "$target\release\maclarp-setup.exe" $setup -Force
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
[IO.File]::WriteAllText("$setup.sha256", "$hash  $(Split-Path -Leaf $setup)`n")
Write-Host "$setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"
Write-Host "SHA-256 $hash"
