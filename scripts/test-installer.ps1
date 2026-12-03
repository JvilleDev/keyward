# Instala lo recien empaquetado, comprueba lo que deja y lo desinstala. Para CI.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

function Invoke-Keyward($program, $arguments) {
    # -Wait espera tambien a lo que el programa deje terminando.
    $run = Start-Process $program -ArgumentList $arguments -Wait -PassThru
    if ($run.ExitCode -ne 0) { throw "$program $arguments termino con el codigo $($run.ExitCode)." }
}

$folder = Join-Path $env:LOCALAPPDATA 'Programs\Keyward'
$app = Join-Path $folder 'keyward.exe'
$shortcuts = @(
    (Join-Path ([Environment]::GetFolderPath('Programs')) 'Keyward.lnk'),
    (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Keyward.lnk'))
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Keyward'
$expected = (cargo pkgid) -replace '.*[#@]', ''

# Dos veces: la segunda instala sobre lo instalado.
foreach ($time in 1, 2) {
    Invoke-Keyward 'target\dist\Keyward-Setup-x86_64.exe' '--install', '--quiet', '--desktop'
}
foreach ($shortcut in $shortcuts) {
    if (-not (Test-Path $shortcut)) { throw "Falta el acceso $shortcut." }
    $target = (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath
    if ($target -ne $app) { throw "$shortcut apunta a '$target'." }
}
$registered = Get-ItemProperty $entry
if ($registered.DisplayVersion -ne $expected) { throw "Windows lista la version '$($registered.DisplayVersion)'." }
# Al encadenar la salida, PowerShell espera a un programa sin consola.
$found = (& $app --version | Out-String).Trim()
if ($found -ne $expected) { throw "La app instalada dice '$found' y no '$expected'." }

Invoke-Keyward $app '--uninstall', '--quiet'
$limit = (Get-Date).AddSeconds(30)
while ((Test-Path $folder) -and (Get-Date) -lt $limit) { Start-Sleep -Milliseconds 500 }
if (Test-Path $folder) { throw "Desinstalar dejo: $(Get-ChildItem $folder -Recurse)" }
if (Test-Path $entry) { throw 'Desinstalar no quito el registro.' }
foreach ($shortcut in $shortcuts) {
    if (Test-Path $shortcut) { throw "Desinstalar dejo $shortcut." }
}
Write-Host "Instalador de Keyward $found comprobado."
