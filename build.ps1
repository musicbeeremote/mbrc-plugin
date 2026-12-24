param(
    [ValidateSet("Debug", "Release")] [string]$Configuration = "Release",
    [ValidateSet("Web", "Rust", "Plugin", "Test")] [string]$Target = "Plugin",
    [switch]$Rust,
    [switch]$Plugin,
    [switch]$Clean,
    [switch]$Log
)

$ErrorActionPreference = "Stop"
$rustTarget = "i686-pc-windows-msvc"

function Find-PluginMSBuild {
    $msbuild = $null
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (Test-Path $vswhere) {
        $msbuild = & $vswhere -latest -prerelease -version "[18.11,)" -products * `
            -requires Microsoft.Component.MSBuild `
            -find "MSBuild\**\Bin\MSBuild.exe" | Select-Object -First 1
    }
    if (-not $msbuild -or -not (Test-Path $msbuild)) {
        $editions = "Community", "Professional", "Enterprise", "BuildTools"
        $candidates = foreach ($base in @($env:ProgramFiles, ${env:ProgramFiles(x86)})) {
            foreach ($edition in $editions) {
                "$base\Microsoft Visual Studio\18\$edition\MSBuild\Current\Bin\MSBuild.exe"
            }
        }
        $msbuild = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    }
    if (-not $msbuild) { Write-Error "MSBuild not found. Install Visual Studio 2026 or Build Tools with MSBuild 18.11 or later."; exit 1 }
    return $msbuild
}

function Build-WebApp {
    Push-Location "$PSScriptRoot\packages\web-app"
    try {
        pnpm install --frozen-lockfile
        if ($LASTEXITCODE) { throw "Web dependency installation failed" }
        pnpm build
        if ($LASTEXITCODE) { throw "Web build failed" }
    }
    finally {
        Pop-Location
    }
}

function Build-NativePlugin {
    Build-WebApp
    $profile = if ($Configuration -eq "Release") { "plugin" } else { "dev" }
    cargo build --locked --target-dir target -p mbrc-core -p mbrc-helper --target $rustTarget --profile $profile
    if ($LASTEXITCODE) { throw "Native build failed" }
}

function Build-PluginSolution {
    $msbuild = Find-PluginMSBuild
    Write-Host "Using MSBuild: $msbuild"
    $logging = @()
    if ($Log) { $logging = @("/fl", "/flp:LogFile=msbuild.log;Verbosity=Normal") }
    & $msbuild MBRC.sln /restore /p:RestoreLockedMode=true /p:Configuration=$Configuration "/p:Platform=Any CPU" /m /v:M /nr:false @logging
    if ($LASTEXITCODE) { throw "Plugin build failed" }
}

function Test-PluginSolution {
    Build-PluginSolution
    Push-Location "$PSScriptRoot\packages\web-app"
    try {
        pnpm test
        if ($LASTEXITCODE) { throw "Web tests failed" }
    }
    finally {
        Pop-Location
    }
    cargo test --workspace --locked --target $rustTarget
    if ($LASTEXITCODE) { throw "Rust tests failed" }
    dotnet test tests/csharp/MusicBeeRemote.Core.Tests.csproj --configuration $Configuration --no-build
    if ($LASTEXITCODE) { throw "Managed tests failed" }
}

if ($Rust -or $Plugin) {
    if ($PSBoundParameters.ContainsKey("Target")) { throw "Use either -Target or the legacy switches" }
    $Target = if ($Plugin) { "Plugin" } else { "Rust" }
}

Push-Location $PSScriptRoot
try {
    if ($Clean -and (Test-Path -LiteralPath ".\build")) {
        Remove-Item -LiteralPath ".\build" -Recurse -Force
    }
    switch ($Target) {
        "Web" { Build-WebApp }
        "Rust" { Build-NativePlugin }
        "Plugin" { Build-PluginSolution }
        "Test" { Test-PluginSolution }
    }
}
finally {
    Pop-Location
}
