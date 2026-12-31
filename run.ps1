param(
    [string]$Url = 'https://www.google.com/',
    [switch]$Release,
    [switch]$Google
)
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath $PSScriptRoot
try {
    $perfil = if ($Release) { 'release' } else { 'debug' }
    $buildArgs = @('build', '--locked', '--offline', '--bin', 'asteroid-desktop')
    if ($Release) { $buildArgs += '--release' }
    & cargo @buildArgs
    if ($LASTEXITCODE -ne 0) { throw 'No se pudo compilar asteroid-desktop.' }

    $exeNombre = if ($IsWindows -or $env:OS -eq 'Windows_NT') { 'asteroid-desktop.exe' } else { 'asteroid-desktop' }
    $exe = Join-Path (Join-Path 'target' $perfil) $exeNombre
    if ($Google) { & $exe --google } else { & $exe $Url }
    if ($LASTEXITCODE -ne 0) { throw 'La interfaz termino con error.' }
} finally {
    Pop-Location
}
