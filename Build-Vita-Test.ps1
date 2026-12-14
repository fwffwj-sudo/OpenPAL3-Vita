param(
    [string]$ToolsDirectory = (Join-Path (Split-Path -Parent $PSScriptRoot) '.pal3-tools'),
    [switch]$Offline,
    [ValidateRange(1, 9999)][int]$BetaBuild
)

$ErrorActionPreference = 'Stop'
$toolsPath = (Resolve-Path -LiteralPath $ToolsDirectory).Path
$env:VITASDK = Join-Path $toolsPath 'vitasdk'
$env:RUSTUP_HOME = Join-Path $toolsPath 'rustup'
$env:CARGO_HOME = Join-Path $toolsPath 'cargo'
$env:CARGO_TARGET_DIR = Join-Path $toolsPath 'target'
$env:CARGO_NET_GIT_FETCH_WITH_CLI = 'true'
$env:FFMPEG_DIR = Join-Path $toolsPath 'ffmpeg-vita'
$env:LIBCLANG_PATH = Join-Path $toolsPath 'libclang/libclang-18.1.1.data/platlib/clang/native'
$env:MSYSTEM = 'MSYS'
$env:PATH = "$(Join-Path $env:VITASDK 'bin');$(Join-Path $env:CARGO_HOME 'bin');$(Join-Path $toolsPath 'msys64/usr/bin');$env:PATH"

$target = 'armv7-sony-vita-newlibeabihf'
$profile = 'vita-release'
$env:CC_armv7_sony_vita_newlibeabihf = 'arm-vita-eabi-gcc'
$env:CXX_armv7_sony_vita_newlibeabihf = 'arm-vita-eabi-g++'
$env:CFLAGS_armv7_sony_vita_newlibeabihf = '-fno-pic -fno-plt'
$env:CXXFLAGS_armv7_sony_vita_newlibeabihf = '-fno-pic -fno-plt'
$vitaSysroot = Join-Path $env:VITASDK 'arm-vita-eabi'
$clangHeaders = Join-Path $toolsPath 'libclang/include'
$env:BINDGEN_EXTRA_CLANG_ARGS = "--target=armv7-none-eabihf -D__vita__ --sysroot=`"$vitaSysroot`" -I`"$vitaSysroot/include`" -isystem `"$clangHeaders`""

$beta = $PSBoundParameters.ContainsKey('BetaBuild')
$previousBetaBuild = $env:OPENPAL3_VITA_BETA_BUILD
$outputPath = Join-Path $PSScriptRoot 'target/vita-test-23'
$titleId = 'PAL3V0001'
$appVersion = '01.22'
$title = 'OpenPAL3 Vita Test'
$packageName = 'OpenPAL3-Vita-v0.1.0-alpha.1.vpk'
$elf = Join-Path $env:CARGO_TARGET_DIR "$target/$profile/yaobow.elf"
if ($beta) {
    $outputPath = Join-Path $PSScriptRoot "target/vita-beta-$BetaBuild"
    if (Test-Path -LiteralPath $outputPath) {
        throw "Beta build $BetaBuild already exists. Use a new build number."
    }
    $titleId = 'PAL3V0002'
    $appVersion = $BetaBuild.ToString('D4').Insert(2, '.')
    $title = 'OpenPAL3 Vita Beta'
    $packageName = "OpenPAL3-Vita-beta-$BetaBuild.vpk"
}

function Invoke-BuildTool {
    param([string]$Tool, [string[]]$Arguments)
    & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "$Tool failed with exit code $LASTEXITCODE"
    }
}

function Apply-CargoPatch {
    param([string]$Crate, [string]$Source, [string]$PatchFile, [string]$PreviousPatchFile)
    $patch = Join-Path $PSScriptRoot "tools/$PatchFile"
    if (-not (Test-Path -LiteralPath $Source -PathType Container)) {
        throw "Fetch the locked Cargo dependencies before building. Missing $Crate at $Source."
    }

    Push-Location $Source
    try {
        & git apply --reverse --check $patch 2>$null
        if ($LASTEXITCODE -eq 0) { return }
        if ($PreviousPatchFile) {
            $previous = Join-Path $PSScriptRoot "tools/$PreviousPatchFile"
            & git apply --reverse --check $previous 2>$null
            if ($LASTEXITCODE -eq 0) {
                Invoke-BuildTool 'git' @('apply', '--reverse', $previous)
            }
        }
        Invoke-BuildTool 'git' @('apply', $patch)
    } finally {
        Pop-Location
    }

    Invoke-BuildTool 'cargo.exe' @(
        '+nightly-2026-12-02', 'clean', '--offline', '-p', $Crate,
        '--target', $target, '--profile', $profile
    )
}

function Apply-RegistryPatch {
    param([string]$Crate, [string]$Version, [string]$PatchFile)
    $source = @(
        Get-ChildItem (Join-Path $env:CARGO_HOME 'registry/src') -Directory |
            ForEach-Object { Join-Path $_.FullName "$Crate-$Version" } |
            Where-Object { Test-Path -LiteralPath $_ -PathType Container }
    )
    if ($source.Count -ne 1) {
        throw "Fetch the locked Cargo dependencies before building. Missing $Crate $Version."
    }
    Apply-CargoPatch $Crate $source[0] $PatchFile
}

Push-Location $PSScriptRoot
try {
    $workPath = $outputPath
    $env:OPENPAL3_VITA_BETA_BUILD = $null
    if ($beta) {
        $env:OPENPAL3_VITA_BETA_BUILD = $BetaBuild.ToString()
        $workPath = Join-Path $PSScriptRoot "target/.vita-beta-$BetaBuild-$([guid]::NewGuid().ToString('N'))"
    }
    New-Item -ItemType Directory -Force -Path $workPath | Out-Null
    Apply-CargoPatch 'p7' (Join-Path $PSScriptRoot 'radiance/protosept') 'vita-protosept.patch'
    Apply-RegistryPatch 'libffi-sys' '4.2.2' 'vita-libffi.patch'
    Apply-RegistryPatch 'xxhash-rust' '0.8.16' 'vita-xxhash.patch'
    $imguiSource = Join-Path $env:CARGO_HOME 'git/checkouts/imgui-rs-vitagl-renderer-89083c53afa7e13c/b8597b9'
    Apply-CargoPatch 'imgui-rs-vitagl-renderer' $imguiSource 'vita-imgui-platform.patch' 'vita-imgui-memory.patch'
    $cargoArgs = @(
        '+nightly-2026-12-02', 'build', '--locked', '-Z', 'build-std=std,panic_abort',
        '--target', $target, '--profile', $profile, '-p', 'yaobow', '--bin', 'yaobow'
    )
    if ($Offline) { $cargoArgs += '--offline' }
    if ($beta) {
        $cargoArgs += @('-Z', 'unstable-options', '--artifact-dir', $workPath)
        $elf = Join-Path $workPath 'yaobow.elf'
    }
    Invoke-BuildTool 'cargo.exe' $cargoArgs

    $strippedElf = Join-Path $workPath 'pal3-vita.elf'
    $velf = Join-Path $workPath 'pal3-vita.velf'
    $eboot = Join-Path $workPath 'eboot.bin'
    $sfo = Join-Path $workPath 'param.sfo'
    $vpk = Join-Path $workPath $packageName
    Invoke-BuildTool 'arm-vita-eabi-strip.exe' @('-g', '-o', $strippedElf, $elf)
    Invoke-BuildTool 'vita-elf-create.exe' @($strippedElf, $velf)
    Invoke-BuildTool 'vita-make-fself.exe' @('-s', $velf, $eboot)
    Invoke-BuildTool 'vita-mksfoex.exe' @('-s', "TITLE_ID=$titleId", '-s', "APP_VER=$appVersion", $title, $sfo)
    Invoke-BuildTool 'vita-pack-vpk.exe' @('-s', $sfo, '-b', $eboot, $vpk)
    if ($beta) {
        $patchHashes = [ordered]@{}
        foreach ($name in 'vita-protosept.patch', 'vita-libffi.patch', 'vita-xxhash.patch', 'vita-imgui-platform.patch') {
            $patchHashes[$name] = (Get-FileHash -LiteralPath "tools/$name").Hash
        }
        $manifest = [ordered]@{
            build = $BetaBuild
            titleId = $titleId
            appVersion = $appVersion
            sourceCommit = (Invoke-BuildTool 'git' @('rev-parse', 'HEAD'))
            sourceStatus = @(Invoke-BuildTool 'git' @('status', '--porcelain', '--untracked-files=all'))
            protoseptCommit = (Invoke-BuildTool 'git' @('-C', 'radiance/protosept', 'rev-parse', 'HEAD'))
            cargoLockSha256 = (Get-FileHash -LiteralPath 'Cargo.lock').Hash
            patchesSha256 = $patchHashes
            vpk = $packageName
            vpkSha256 = (Get-FileHash -LiteralPath $vpk).Hash
            debugElf = 'yaobow.elf'
            debugElfSha256 = (Get-FileHash -LiteralPath $elf).Hash
        }
        $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $workPath 'build-manifest.json') -Encoding utf8
        [System.IO.Directory]::Move($workPath, $outputPath)
    }
    Get-FileHash -LiteralPath (Join-Path $outputPath $packageName) -Algorithm SHA256
} finally {
    $env:OPENPAL3_VITA_BETA_BUILD = $previousBetaBuild
    Pop-Location
}
