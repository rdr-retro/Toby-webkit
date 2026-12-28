param(
    [string]$Sdk = $(if ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT } elseif ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }),
    [string]$Ndk = $env:ANDROID_NDK_HOME,
    [string]$KeyStore = "$HOME\.android\debug.keystore"
)
$ErrorActionPreference = 'Stop'
function Invoke-BuildTool([string]$File, [string[]]$Arguments) {
    & $File @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$File failed ($LASTEXITCODE)" }
}
$bt = (Get-ChildItem "$Sdk/build-tools" -Directory | Where-Object Name -Match '^\d+\.\d+\.\d+$' |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1).FullName
$platform = Get-ChildItem "$Sdk/platforms" -Directory | Where-Object Name -Match '^android-\d+(\.\d+)?$' |
    Sort-Object { [double]($_.Name -replace '^android-', '') } -Descending | Select-Object -First 1
$jar = "$($platform.FullName)/android.jar"
if (!(Test-Path $jar) -or !(Test-Path "$bt/aapt2.exe")) { throw 'Android SDK not found. Specify -Sdk.' }
$out = [IO.Path]::GetFullPath("$PSScriptRoot/../../target/toby-nav")
$tmp = Join-Path $out ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path "$tmp/gen","$tmp/cls","$tmp/dex" -Force | Out-Null
try {
    if (!$Ndk) {
        $Ndk = (Get-ChildItem "$Sdk/ndk" -Directory | Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1).FullName
    }
    $clang = "$Ndk/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe"
    if (!(Test-Path $clang)) { throw 'Android NDK not found. Specify -Ndk.' }
    $native = [IO.Path]::GetFullPath("$out/../toby-native")
    $targets = @{ 'arm64-v8a' = 'aarch64-linux-android'; 'armeabi-v7a' = 'armv7-linux-androideabi' }
    $oldFlags = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        foreach ($arch in $targets.Values) {
            $abi = $arch.Replace('armv7-', 'armv7a-')
            $env:CARGO_ENCODED_RUSTFLAGS = @('-C',"linker=$clang",'-C','linker-flavor=gcc','-C',"link-arg=--target=${abi}30",'-C','link-arg=-Wl,-z,max-page-size=16384') -join [char]31
            Invoke-BuildTool cargo @('build','--manifest-path',"$PSScriptRoot/native/Cargo.toml",'--release','--locked','--target',$arch,'--target-dir',$native)
        }
    } finally { $env:CARGO_ENCODED_RUSTFLAGS = $oldFlags }
    Invoke-BuildTool "$bt/aapt2.exe" @('compile','--no-crunch','--dir',"$PSScriptRoot/res",'-o',"$tmp/res.zip")
    Invoke-BuildTool "$bt/aapt2.exe" @('link','-o',"$tmp/app.apk",'-I',$jar,'--manifest',"$PSScriptRoot/AndroidManifest.xml",'--java',"$tmp/gen","$tmp/res.zip")
    $sources = (Get-ChildItem "$PSScriptRoot/src","$tmp/gen" -Filter '*.java' -Recurse).FullName
    Invoke-BuildTool javac (@('-encoding','UTF-8','-source','17','-target','17','-classpath',$jar,'-d',"$tmp/cls") + $sources)
    $classes = (Get-ChildItem "$tmp/cls" -Filter '*.class' -Recurse).FullName
    Invoke-BuildTool java (@('-cp',"$bt/lib/d8.jar",'com.android.tools.r8.D8','--release','--min-api','30','--lib',$jar,'--output',"$tmp/dex") + $classes)
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::Open("$tmp/app.apk",'Update')
    try {
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,"$tmp/dex/classes.dex",'classes.dex',[IO.Compression.CompressionLevel]::NoCompression)
        foreach ($abi in $targets.Keys) {
            $so = "$native/$($targets[$abi])/release/libtoby.so"
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$so,"lib/$abi/libtoby.so",[IO.Compression.CompressionLevel]::Optimal)
        }
    } finally { $zip.Dispose() }
    Invoke-BuildTool "$bt/zipalign.exe" @('-f','4',"$tmp/app.apk","$tmp/aligned.apk")
    if (!(Test-Path $KeyStore)) {
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $KeyStore) | Out-Null
        Invoke-BuildTool keytool @('-genkeypair','-keystore',$KeyStore,'-storepass','android','-keypass','android','-alias','androiddebugkey','-keyalg','RSA','-keysize','2048','-validity','10000','-dname','CN=Android Debug')
    }
    Invoke-BuildTool java @('-jar',"$bt/lib/apksigner.jar",'sign','--ks',$KeyStore,'--ks-pass','pass:android','--key-pass','pass:android','--out',"$tmp/Toby nav.apk","$tmp/aligned.apk")
    Invoke-BuildTool java @('-jar',"$bt/lib/apksigner.jar",'verify',"$tmp/Toby nav.apk")
    Copy-Item -LiteralPath "$tmp/Toby nav.apk" -Destination $out -Force
    Write-Output "$out\Toby nav.apk"
} finally {
    if ((Split-Path -Parent $tmp) -eq $out -and (Split-Path -Leaf $tmp) -match '^[a-f0-9-]{36}$') {
        Remove-Item -LiteralPath $tmp -Recurse -Force
    }
}
