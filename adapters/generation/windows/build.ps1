param(
    [ValidateSet('x64', 'arm64')]
    [string]$Architecture = 'x64'
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$build = Join-Path $root 'target/windows-image-build'
$layout = Join-Path $root "target/windows-image-$Architecture"
$project = Join-Path $PSScriptRoot 'cpt-windows-image.csproj'
$dotnet = Get-Command dotnet.exe -ErrorAction SilentlyContinue
$sdk = if ($dotnet) { $dotnet.Source } else { Join-Path $env:ProgramFiles 'dotnet/dotnet.exe' }
& $sdk publish $project -c Release -r "win-$Architecture" --self-contained --artifacts-path $build -o $layout
if ($LASTEXITCODE) { throw "dotnet publish failed ($LASTEXITCODE)" }

$manifest = [xml](Get-Content -LiteralPath (Join-Path $PSScriptRoot 'AppxManifest.xml') -Raw)
$manifest.Package.Identity.ProcessorArchitecture = $Architecture
$manifest.Save((Join-Path $layout 'AppxManifest.xml'))

Add-Type -AssemblyName System.Drawing
$assets = Join-Path $layout 'Assets'
New-Item -ItemType Directory -Path $assets -Force | Out-Null
foreach ($logo in @{ StoreLogo = 50; Square150x150Logo = 150; Square44x44Logo = 44 }.GetEnumerator()) {
    $size = $logo.Value
    $bitmap = [Drawing.Bitmap]::new($size, $size)
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.Clear([Drawing.Color]::MidnightBlue)
        $graphics.FillRectangle([Drawing.Brushes]::White, $size / 4, $size / 4, $size / 2, $size / 2)
        $bitmap.Save((Join-Path $assets "$($logo.Key).png"), [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $graphics.Dispose()
        $bitmap.Dispose()
    }
}

Write-Output "Package layout: $layout"
