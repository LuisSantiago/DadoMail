param(
  [string]$Target = 'x86_64-pc-windows-msvc',
  [string]$Output = 'store-package'
)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$app = 'DadoMail'
$exe = 'dadomail.exe'
$versionMatch = Select-String -Path 'native/Cargo.toml' -Pattern '^version = "([^"]+)"$' | Select-Object -First 1
if (!$versionMatch) { throw 'Native Cargo package version not found.' }
$version = $versionMatch.Matches[0].Groups[1].Value
$parts = $version.Split('.')
if ($parts.Count -ne 3 -or ($parts | Where-Object { $_ -notmatch '^\d+$' })) { throw 'Expected a semantic version with three numeric parts.' }
$packageVersion = $env:STORE_PACKAGE_VERSION
if (!$packageVersion) { $packageVersion = "$([int]$parts[0]+1).$($parts[1]).$($parts[2]).0" }
if ($packageVersion -notmatch '^[1-9]\d*\.\d+\.\d+\.0$' -or ($packageVersion.Split('.') | Where-Object { [int64]$_ -gt 65535 })) { throw 'Invalid Store package version (first component > 0, fourth = 0).' }
$name = $env:STORE_PACKAGE_NAME
$publisher = $env:STORE_PUBLISHER
$publisherDisplay = $env:STORE_PUBLISHER_DISPLAY_NAME
$provided = @(@($name,$publisher,$publisherDisplay) | Where-Object { ![string]::IsNullOrWhiteSpace($_) }).Count
if ($provided -ne 0 -and $provided -ne 3) { throw 'Set all three STORE_PACKAGE_NAME, STORE_PUBLISHER and STORE_PUBLISHER_DISPLAY_NAME variables together.' }
$kind = 'Store'
if ($provided -eq 0) {
  $name = "DadoEstudio.$app.Test"
  $publisher = 'CN=DadoEstudio Test'
  $publisherDisplay = 'Dado Estudio (test)'
  $kind = 'TEST-IDENTITY'
  Write-Warning 'Building a test package. This identity cannot be submitted to Partner Center.'
}
if ($name -notmatch '^[A-Za-z0-9.-]{3,50}$') { throw 'Invalid package identity name.' }
if ($Target -ne 'x86_64-pc-windows-msvc') { throw 'This script currently packages x64 Windows only.' }
$source = "native/target/$Target/release/$exe"
if (!(Test-Path -LiteralPath $source)) { throw "Missing application executable: $source" }
$stage = Join-Path ([System.IO.Path]::GetTempPath()) ([Guid]::NewGuid().ToString())
$assets = Join-Path $stage 'Assets'
New-Item -ItemType Directory -Force -Path $assets,$Output | Out-Null
$outDir = (Resolve-Path $Output).Path
try {
  Copy-Item -LiteralPath $source -Destination (Join-Path $stage $exe)
  Copy-Item -LiteralPath "LICENSE" -Destination (Join-Path $stage "LICENSE.txt")
  Copy-Item -LiteralPath "native/ui/icons/LICENSE" -Destination (Join-Path $stage "THIRD-PARTY-NOTICES.txt")
  Add-Type -AssemblyName System.Drawing
  $image = [System.Drawing.Image]::FromFile((Resolve-Path 'native/assets/icon.png').Path)
  try {
    foreach ($asset in @(@{Name='Square150x150Logo.png';Size=150},@{Name='Square44x44Logo.png';Size=44},@{Name='StoreLogo.png';Size=50})) {
      $bitmap = [System.Drawing.Bitmap]::new($asset.Size,$asset.Size)
      $g = [System.Drawing.Graphics]::FromImage($bitmap)
      try {
        $g.Clear([System.Drawing.Color]::Transparent)
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.DrawImage($image,0,0,$asset.Size,$asset.Size)
        $bitmap.Save((Join-Path $assets $asset.Name),[System.Drawing.Imaging.ImageFormat]::Png)
      } finally { $g.Dispose(); $bitmap.Dispose() }
    }
  } finally { $image.Dispose() }
  $p = [System.Security.SecurityElement]::Escape($publisher)
  $pd = [System.Security.SecurityElement]::Escape($publisherDisplay)
  $manifest = @"
<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
 xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
 xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
 IgnorableNamespaces="uap rescap">
 <Identity Name="$name" Publisher="$p" Version="$packageVersion" ProcessorArchitecture="x64"/>
 <Properties>
  <DisplayName>$app</DisplayName>
  <PublisherDisplayName>$pd</PublisherDisplayName>
  <Logo>Assets\StoreLogo.png</Logo>
 </Properties>
 <Dependencies>
  <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.22000.0" MaxVersionTested="10.0.26100.0"/>
 </Dependencies>
 <Resources><Resource Language="en-us"/><Resource Language="es-es"/></Resources>
 <Applications>
  <Application Id="App" Executable="$exe" EntryPoint="Windows.FullTrustApplication">
   <uap:VisualElements DisplayName="$app" Description="$app desktop application"
    BackgroundColor="transparent" Square150x150Logo="Assets\Square150x150Logo.png" Square44x44Logo="Assets\Square44x44Logo.png"/>
  </Application>
 </Applications>
 <Capabilities><Capability Name="internetClient"/><rescap:Capability Name="runFullTrust"/></Capabilities>
</Package>
"@
  Set-Content -LiteralPath (Join-Path $stage 'AppxManifest.xml') -Value $manifest -Encoding utf8
  $sdk = Join-Path (Join-Path (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits') '10') 'bin'
  $makeappx = Get-ChildItem -LiteralPath $sdk -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'x64\makeappx.exe') } | Sort-Object Name -Descending | Select-Object -First 1
  if (!$makeappx) { throw 'Windows SDK MakeAppx tool not found.' }
  $tool = Join-Path $makeappx.FullName 'x64\makeappx.exe'
  $package = Join-Path $outDir "$($app)_$($version)_x64_$kind.msix"
  & $tool pack /d $stage /p $package /o
  if ($LASTEXITCODE -ne 0) { throw "MakeAppx failed: $LASTEXITCODE" }
  # Validate the resulting archive independently of its source directory.
  $unpack = "$stage-unpacked"
  try {
    & $tool unpack /p $package /d $unpack /o
    if ($LASTEXITCODE -ne 0) { throw 'MSIX archive validation failed.' }
    if ((Get-FileHash $source).Hash -ne (Get-FileHash (Join-Path $unpack $exe)).Hash) { throw 'Packaged executable differs from the built binary.' }
    [xml]$checkedManifest = Get-Content (Join-Path $unpack 'AppxManifest.xml') -Raw
    if ($checkedManifest.Package.Identity.Name -ne $name -or $checkedManifest.Package.Identity.Publisher -ne $publisher) { throw 'Package identity verification failed.' }
  } finally { Remove-Item -LiteralPath $unpack -Recurse -Force -ErrorAction SilentlyContinue }
  Copy-Item (Join-Path $stage 'AppxManifest.xml') $outDir
  $hash = (Get-FileHash $package -Algorithm SHA256).Hash.ToLowerInvariant()
  Set-Content -LiteralPath (Join-Path $outDir 'SHA256SUMS.txt') -Value "$hash  $([IO.Path]::GetFileName($package))" -Encoding ascii
  Write-Host "Created unsigned $kind MSIX: $package"
} finally { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
