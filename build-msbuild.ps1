# Build script using MSBuild directly (similar to build.bat)
param(
    [string]$Configuration = "Release"
)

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

if (-not $msbuild) {
    Write-Error "MSBuild not found. Please install Visual Studio 2026 or Build Tools with MSBuild 18.11 or later."
    exit 1
}

Write-Host "Using MSBuild: $msbuild" -ForegroundColor Green
Write-Host "Configuration: $Configuration" -ForegroundColor Green

# Clean previous output
if (Test-Path ".\build") {
    Write-Host "Cleaning previous build output..." -ForegroundColor Yellow
    Remove-Item -Path ".\build" -Recurse -Force
}

# Restore packages
Write-Host "`nRestoring NuGet packages..." -ForegroundColor Yellow
& $msbuild MBRC.sln /t:Restore /p:Configuration="$Configuration" /v:M

if ($LASTEXITCODE -ne 0) {
    Write-Error "Package restore failed"
    exit $LASTEXITCODE
}

# Build solution
Write-Host "`nBuilding solution..." -ForegroundColor Yellow
& $msbuild MBRC.sln /p:Configuration="$Configuration" /p:Platform="Any CPU" /m /v:M /fl /flp:LogFile=msbuild.log`;Verbosity=Normal /nr:false

if ($LASTEXITCODE -ne 0) {
    Write-Error "Build failed. Check msbuild.log for details."
    exit $LASTEXITCODE
}

Write-Host "`nBuild completed successfully!" -ForegroundColor Green