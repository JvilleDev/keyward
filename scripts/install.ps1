# Descarga la ultima version publicada de Keyward y la instala para este usuario.
#
#   irm https://raw.githubusercontent.com/JvilleDev/keyward/main/scripts/install.ps1 | iex
#
# $env:KEYWARD_VERSION = 'v0.3.0' elige una version; $env:KEYWARD_DIR, la carpeta.
# Va sin tildes: Windows PowerShell las lee mal en un script sin marca de codificacion.
& {
    $ErrorActionPreference = 'Stop'
    # La barra de progreso de Windows PowerShell hace lentisimas las descargas.
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repository = 'https://github.com/JvilleDev/keyward'
    $asset = 'Keyward-windows-x86_64.zip'
    $from = if ($env:KEYWARD_VERSION) { "$repository/releases/download/$env:KEYWARD_VERSION" } else { "$repository/releases/latest/download" }
    $folder = if ($env:KEYWARD_DIR) { $env:KEYWARD_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\Keyward' }

    $work = Join-Path ([IO.Path]::GetTempPath()) ("keyward-" + [Guid]::NewGuid())
    New-Item $work -ItemType Directory | Out-Null
    try {
        Write-Host '==> Descargando Keyward'
        Invoke-WebRequest "$from/$asset" -OutFile "$work\$asset" -UseBasicParsing
        Invoke-WebRequest "$from/$asset.sha256" -OutFile "$work\$asset.sha256" -UseBasicParsing
        $expected = (Get-Content "$work\$asset.sha256" -Raw).Split(' ')[0]
        if ((Get-FileHash "$work\$asset" -Algorithm SHA256).Hash -ne $expected) {
            throw 'La descarga no coincide con su suma de verificacion.'
        }

        Write-Host "==> Instalando en $folder"
        Expand-Archive "$work\$asset" "$work\app" -Force
        New-Item $folder -ItemType Directory -Force | Out-Null
        Copy-Item "$work\app\*" $folder -Recurse -Force

        $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut(
            (Join-Path ([Environment]::GetFolderPath('Programs')) 'Keyward.lnk'))
        $shortcut.TargetPath = Join-Path $folder 'keyward.exe'
        $shortcut.WorkingDirectory = $folder
        $shortcut.Save()
        Write-Host 'Keyward instalado. Abrelo desde el menu Inicio.'
    }
    finally {
        Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
