# Deja en target\dist lo que una version publica para Windows: el programa comprimido y su suma.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

cargo build --release --locked --target-dir target
if ($LASTEXITCODE -ne 0) { throw 'La compilacion fallo.' }

$asset = 'Keyward-windows-x86_64.zip'
$staging = 'target\bundle\windows'
if (Test-Path $staging) { Remove-Item $staging -Recurse -Force }
New-Item $staging, 'target\dist' -ItemType Directory -Force | Out-Null
Copy-Item 'target\release\keyward.exe', 'LICENSE' $staging
Copy-Item 'licenses\*.txt' $staging
Compress-Archive -Path "$staging\*" -DestinationPath "target\dist\$asset" -Force

$sum = (Get-FileHash "target\dist\$asset" -Algorithm SHA256).Hash.ToLower()
Set-Content "target\dist\$asset.sha256" "$sum  $asset" -Encoding ascii
