# Unified build for MusicBee Remote: the Rust core (mbrc_core.dll, x86), the
# elevated helper (mbrc-helper.exe, x86) and the C# plugin (mb_remote.dll). By
# default builds both sides; pass -Rust or -Plugin to build just one.
#
#   .\build.ps1                      # both, Release
#   .\build.ps1 -Configuration Debug # both, Debug (copies to app\MusicBee\Plugins)
#   .\build.ps1 -Rust                # just the Rust core (and the bundle it embeds)
#   .\build.ps1 -Plugin              # just the C# plugin
#   .\build.ps1 -Clean               # remove build output first
#
# The web app is an input to the Rust core rather than a product beside it: the
# core embeds packages\web-app\dist, so it is rebuilt whenever the core is.
#
# The Rust core is built for i686-pc-windows-msvc (the plugin is x86/net48) with
# the `plugin` profile (panic = "unwind" so a Rust panic can't abort MusicBee).
param(
    [ValidateSet("Debug", "Release")] [string]$Configuration = "Release",
    [switch]$Rust,
    [switch]$Plugin,
    [switch]$Clean,
    [switch]$SetupHooks
)

$ErrorActionPreference = "Stop"
$root = $PSScriptRoot
$target = "i686-pc-windows-msvc"

# No selector => build everything; a selector limits to that component.
$buildRust = $Rust -or (-not $Rust -and -not $Plugin)
$buildPlugin = $Plugin -or (-not $Rust -and -not $Plugin)

function Write-Step($msg) { Write-Host "`n==> $msg" -ForegroundColor Cyan }

# Hooks live in tools\hooks so they are versioned and reviewable; .git\hooks is
# per-clone and invisible. Pointing core.hooksPath at them is the one manual step
# that cannot be committed, so it gets a switch rather than a paragraph in the
# README that everyone skips.
if ($SetupHooks) {
    Write-Step "Pointing git at tools\hooks"
    git -C $root config core.hooksPath tools/hooks
    if ($LASTEXITCODE -ne 0) { throw "could not set core.hooksPath" }
    Write-Host "core.hooksPath = $(git -C $root config --get core.hooksPath)"
    Write-Host "pre-commit: formatting. pre-push: clippy, tests, bindings drift, dotnet format."
    Write-Host "Skip either with MBRC_SKIP_HOOKS=1. See tools\hooks\README.md."
    exit 0
}

if ($Clean -and (Test-Path "$root\build")) {
    Write-Step "Cleaning build output"
    Remove-Item "$root\build" -Recurse -Force
}

# ----------------------------------------------------------------- Web app ---
# The core embeds packages\web-app\dist, so the bundle is an input to the Rust
# build and not a separate artifact. Skipping it does not produce a plugin with
# no web remote, it produces one whose web remote answers "web app not built",
# so this stops rather than shipping that.
#
# The plugin's MSBuild target invokes this script again as `-Rust`, so a full
# build would otherwise build the bundle twice. The marker is process-scoped and
# inherited by that child, and a fresh run of this script never sees it.
if ($buildRust -and -not $env:MBRC_WEB_BUILT) {
    Write-Step "Building the web app (packages\web-app -> dist)"

    if (-not (Get-Command pnpm -ErrorAction SilentlyContinue)) {
        throw "pnpm is required to build the web app the core embeds (https://pnpm.io/installation). Use -Plugin to build only the C# side."
    }

    Push-Location "$root\packages\web-app"
    try {
        # --frozen-lockfile so a lockfile left behind fails here rather than
        # quietly resolving to something nobody has tested.
        pnpm install --frozen-lockfile
        if ($LASTEXITCODE -ne 0) { throw "pnpm install failed" }
        pnpm build
        if ($LASTEXITCODE -ne 0) { throw "the web app build failed" }
    }
    finally {
        Pop-Location
    }

    $env:MBRC_WEB_BUILT = "1"
}

# ---------------------------------------------------------------- Rust core ---
if ($buildRust) {
    Write-Step "Building Rust core + helper (mbrc-core, mbrc-helper, $target, $Configuration)"

    if (-not (rustup target list --installed | Select-String -SimpleMatch $target)) {
        Write-Host "Installing rust target $target..." -ForegroundColor Yellow
        rustup target add $target
    }

    # Release -> the size-optimised, unwind `plugin` profile; Debug -> dev.
    # The helper is built with the same profile as the core rather than plain
    # `release`: it shares dependencies with the core, so one profile means one
    # set of compiled artifacts and one output directory. `panic = "unwind"`
    # exists for the cdylib's FFI catch_unwind and is simply inert in an exe.
    if ($Configuration -eq "Release") {
        cargo build --locked -p mbrc-core -p mbrc-helper --target $target --profile plugin
        $profileDir = "plugin"
    }
    else {
        cargo build --locked -p mbrc-core -p mbrc-helper --target $target
        $profileDir = "debug"
    }
    if ($LASTEXITCODE -ne 0) { Write-Error "Rust build failed"; exit $LASTEXITCODE }

    $script:CoreDll = "$root\target\$target\$profileDir\mbrc_core.dll"
    if (-not (Test-Path $script:CoreDll)) { Write-Error "mbrc_core.dll not found at $($script:CoreDll)"; exit 1 }
    Write-Host "Built $($script:CoreDll)" -ForegroundColor Green

    $script:HelperExe = "$root\target\$target\$profileDir\mbrc-helper.exe"
    if (-not (Test-Path $script:HelperExe)) { Write-Error "mbrc-helper.exe not found at $($script:HelperExe)"; exit 1 }
    Write-Host "Built $($script:HelperExe)" -ForegroundColor Green
}

# ---------------------------------------------------------------- C# plugin ---
if ($buildPlugin) {
    Write-Step "Locating MSBuild"
    $msbuild = $null
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $msbuild = & $vswhere -latest -prerelease -products * `
            -requires Microsoft.Component.MSBuild `
            -find "MSBuild\**\Bin\MSBuild.exe" | Select-Object -First 1
    }
    if (-not $msbuild -or -not (Test-Path $msbuild)) {
        $editions = "Community", "Professional", "Enterprise", "BuildTools"
        $candidates = foreach ($base in @($env:ProgramFiles, ${env:ProgramFiles(x86)})) {
            foreach ($ver in "18", "2022") {
                foreach ($edition in $editions) {
                    "$base\Microsoft Visual Studio\$ver\$edition\MSBuild\Current\Bin\MSBuild.exe"
                }
            }
        }
        $msbuild = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    if (-not $msbuild) { Write-Error "MSBuild not found. Install Visual Studio 2026 (or 2022) with the MSBuild component."; exit 1 }
    Write-Host "Using MSBuild: $msbuild" -ForegroundColor Green

    Write-Step "Restoring NuGet packages"
    & $msbuild "$root\MBRC.sln" /t:Restore /p:Configuration="$Configuration" /v:M
    if ($LASTEXITCODE -ne 0) { Write-Error "Package restore failed"; exit $LASTEXITCODE }

    Write-Step "Building plugin ($Configuration)"
    & $msbuild "$root\MBRC.sln" /p:Configuration="$Configuration" /p:Platform="Any CPU" /m /v:M /nr:false
    if ($LASTEXITCODE -ne 0) { Write-Error "Plugin build failed"; exit $LASTEXITCODE }
}

# ------------------------------ Stage the native core dll and the helper -------
# Place mbrc_core.dll and mbrc-helper.exe side-by-side with mb_remote.dll
# wherever the plugin lives. The plugin resolves the helper by its own directory,
# so all three have to travel together.
if ($buildRust -and $script:CoreDll) {
    $dests = @()
    $pluginOut = "$root\build\bin\plugin\$Configuration\net48"
    if (Test-Path $pluginOut) { $dests += $pluginOut }
    if ($Configuration -eq "Debug") {
        $pluginsFolder = "$root\app\MusicBee\Plugins"
        if (Test-Path $pluginsFolder) { $dests += $pluginsFolder }
    }
    foreach ($dest in $dests) {
        Copy-Item $script:CoreDll -Destination $dest -Force
        Write-Host "Staged mbrc_core.dll -> $dest" -ForegroundColor Green
        Copy-Item $script:HelperExe -Destination $dest -Force
        Write-Host "Staged mbrc-helper.exe -> $dest" -ForegroundColor Green
    }
}

Write-Host "`nBuild completed successfully!" -ForegroundColor Green
