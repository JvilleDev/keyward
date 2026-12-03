# Deja en target\dist lo que una version publica para Windows: el programa, que
# descargan las actualizaciones, una copia con nombre de instalador y sus sumas.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

cargo build --release --locked --target-dir target
if ($LASTEXITCODE -ne 0) { throw 'La compilacion fallo.' }

if (Test-Path 'target\dist') { Remove-Item 'target\dist' -Recurse -Force }
New-Item 'target\dist' -ItemType Directory | Out-Null

# Keyward se comporta como instalador cuando su nombre lleva "Setup".
foreach ($asset in 'Keyward-windows-x86_64.exe', 'Keyward-Setup-x86_64.exe') {
    Copy-Item 'target\release\keyward.exe' "target\dist\$asset"
    $sum = (Get-FileHash "target\dist\$asset" -Algorithm SHA256).Hash.ToLower()
    Set-Content "target\dist\$asset.sha256" "$sum  $asset" -Encoding ascii
}
