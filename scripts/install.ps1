# Descarga el instalador de la ultima version de Keyward, lo comprueba y lo ejecuta.
#
#   irm https://raw.githubusercontent.com/JvilleDev/keyward/main/scripts/install.ps1 | iex
#
# $env:KEYWARD_VERSION = 'v0.3.1' elige una version (desde la 0.3.1); $env:KEYWARD_DIR, la carpeta.
# Va sin tildes: Windows PowerShell las lee mal en un script sin marca de codificacion.
& {
    $ErrorActionPreference = 'Stop'
    # La barra de progreso de Windows PowerShell hace lentisimas las descargas.
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $repository = 'https://github.com/JvilleDev/keyward'
    $asset = 'Keyward-Setup-x86_64.exe'
    $from = if ($env:KEYWARD_VERSION) { "$repository/releases/download/$env:KEYWARD_VERSION" } else { "$repository/releases/latest/download" }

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

        Write-Host '==> Instalando'
        $options = @('--install', '--quiet')
        if ($env:KEYWARD_DIR) { $options += '--dir', "`"$env:KEYWARD_DIR`"" }
        $setup = Start-Process "$work\$asset" -ArgumentList $options -Wait -PassThru
        if ($setup.ExitCode -ne 0) { throw "El instalador termino con el codigo $($setup.ExitCode)." }
        Write-Host 'Keyward instalado. Abrelo desde el menu Inicio.'
    }
    finally {
        Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
