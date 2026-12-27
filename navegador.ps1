param(
    [string]$Url = "https://www.google.com/",
    [switch]$Prueba,
    [switch]$PruebaGoogle
)
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath $PSScriptRoot
try {
    $python = Get-Command python3,python -CommandType Application -ErrorAction SilentlyContinue |
        Where-Object { $_.Source -notmatch 'Microsoft\\WindowsApps\\python' } | Select-Object -First 1
    if (-not $python) { throw 'Instala Python 3 con Tk (tkinter).' }
    & $python.Source -c 'import tkinter,sys; assert sys.version_info >= (3,9)'
    if ($LASTEXITCODE) { throw 'Se necesita Python 3.9 o posterior con tkinter.' }
    $null = Get-Command curl -CommandType Application
    $null = Get-Command cargo -CommandType Application
    cargo build --locked --offline --target-dir target
    if ($LASTEXITCODE) { throw 'No se pudo compilar el motor ASTEROID.' }
    $options = @()
    if ($Prueba) { $options += '--test' }
    if ($PruebaGoogle) { $options += '--google' }
    & $python.Source -B navegador.py @options -- $Url
    if ($LASTEXITCODE) { throw 'El navegador ha terminado con un error.' }
} finally {
    Pop-Location
}
