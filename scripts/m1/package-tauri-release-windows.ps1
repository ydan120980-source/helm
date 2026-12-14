param(
    [string]$TargetDir = $env:CARGO_TARGET_DIR,
    [string]$OutputDirectory,
    [string[]]$CargoArguments = @('--locked'),
    [string]$PreviewVersion,
    [ValidateSet('x86_64-pc-windows-gnu', 'x86_64-pc-windows-msvc')]
    [string]$Target = 'x86_64-pc-windows-gnu',
    [ValidateRange(1, 4)]
    [int]$BuildJobs = 1,
    [switch]$ManualPreview,
    [switch]$RequireAuthenticode,
    [switch]$CheckOnly
)

$ErrorActionPreference = 'Stop'
$repository = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$target = $Target
$cli = '@tauri-apps/cli@2.12.6'
$privateKeyConfigured = -not [string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY)
$publicKeyConfigured = -not [string]::IsNullOrWhiteSpace($env:QUOTADOCK_UPDATER_PUBLIC_KEY)
$signCommand = if ($env:WINDOWS_SIGN_COMMAND) { $env:WINDOWS_SIGN_COMMAND.Trim() } else { '' }
$certThumbprint = if ($env:WINDOWS_CERTIFICATE_THUMBPRINT) { ($env:WINDOWS_CERTIFICATE_THUMBPRINT -replace '\s+', '').ToUpperInvariant() } else { '' }
$timestampUrl = if ($env:WINDOWS_TIMESTAMP_URL) { $env:WINDOWS_TIMESTAMP_URL.Trim() } else { '' }
if ($signCommand -and $certThumbprint) {
    throw 'AMBIGUOUS_AUTHENTICODE_CONFIG'
}
if ($signCommand -and -not $signCommand.Contains('%1')) {
    throw 'INVALID_WINDOWS_SIGN_COMMAND'
}
if ($certThumbprint -and $certThumbprint -notmatch '^[0-9A-F]{40}$') {
    throw 'INVALID_WINDOWS_THUMBPRINT'
}
if ($timestampUrl) {
    $parsedTs = $null
    if (-not [Uri]::TryCreate($timestampUrl, [UriKind]::Absolute, [ref]$parsedTs) -or
        ($parsedTs.Scheme -ne 'http' -and $parsedTs.Scheme -ne 'https') -or
        -not [string]::IsNullOrEmpty($parsedTs.UserInfo)) {
        throw 'INVALID_WINDOWS_TIMESTAMP_URL'
    }
}
$authenticodeMode = if ($signCommand) { 'sign-command' } elseif ($certThumbprint) { 'thumbprint' } else { 'unsigned' }
$authenticodeConfigured = $authenticodeMode -ne 'unsigned'
$targetReady = $TargetDir -and [IO.Path]::IsPathRooted($TargetDir) -and (Test-Path -LiteralPath $TargetDir -PathType Container)
if ($PreviewVersion -and (!$ManualPreview -or $PreviewVersion -notmatch '^\d+\.\d+\.\d+(?:-preview(?:\.\d+)?)?$')) {
    throw 'INVALID_MANUAL_PREVIEW_VERSION'
}
$updaterReady = [bool]($ManualPreview -or ($privateKeyConfigured -and $publicKeyConfigured))
$authenticodeReady = [bool](!$RequireAuthenticode -or $authenticodeConfigured)
$status = [ordered]@{
    updateMode = if ($ManualPreview) { 'manual-preview' } else { 'signed-updater' }
    updaterPublicKeyConfigured = $publicKeyConfigured
    updaterSigningKeyConfigured = $privateKeyConfigured
    authenticodeMode = $authenticodeMode
    authenticodeConfigured = $authenticodeConfigured
    requireAuthenticode = [bool]$RequireAuthenticode
    readyForSelectedMode = [bool]($targetReady -and $updaterReady -and $authenticodeReady)
    existingCargoTarget = [bool]$targetReady
    cliVersion = $cli
    target = $target
}
if ($CheckOnly) {
    $status | ConvertTo-Json
    return
}
if (!$updaterReady) { throw 'UPDATER_SIGNING_NOT_CONFIGURED' }
if (!$authenticodeReady) { throw 'AUTHENTICODE_SIGNING_NOT_CONFIGURED' }
if (!$targetReady) { throw 'RELEASE_TARGET_NOT_CONFIGURED' }
if (!$OutputDirectory) {
    $OutputDirectory = if ($ManualPreview) { 'artifacts/m6-manual-preview' } else { 'artifacts/m6-release' }
}

$targetRoot = (Resolve-Path -LiteralPath $TargetDir).Path
$drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($targetRoot))
$memory = (Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory
if ($drive.AvailableFreeSpace -lt 15GB -or $memory -lt 2000000) { throw 'RELEASE_BUILD_RESOURCES_LOW' }
if (Get-CimInstance Win32_Process -Filter "Name='cargo.exe' OR Name='rustc.exe' OR Name='makensis.exe'") {
    throw 'RELEASE_BUILD_ALREADY_RUNNING'
}

function ConvertTo-NestedHashtable($InputObject) {
    if ($null -eq $InputObject) { return $null }
    if ($InputObject -is [System.Collections.IDictionary]) {
        $ht = [ordered]@{}
        foreach ($k in $InputObject.Keys) { $ht[$k] = ConvertTo-NestedHashtable $InputObject[$k] }
        return $ht
    }
    if ($InputObject -is [pscustomobject]) {
        $ht = [ordered]@{}
        foreach ($prop in $InputObject.PSObject.Properties) { $ht[$prop.Name] = ConvertTo-NestedHashtable $prop.Value }
        return $ht
    }
    if ($InputObject -is [System.Collections.IEnumerable] -and -not ($InputObject -is [string])) {
        $arr = @()
        foreach ($item in $InputObject) { $arr += ,(ConvertTo-NestedHashtable $item) }
        return ,$arr
    }
    return $InputObject
}

function Write-Utf8NoBom([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text, [Text.UTF8Encoding]::new($false))
}

Push-Location -LiteralPath $repository
$overlayPath = $null
$originalPublicKey = $env:QUOTADOCK_UPDATER_PUBLIC_KEY
try {
    $base = Get-Content -LiteralPath 'src-tauri/tauri.conf.json' -Raw | ConvertFrom-Json
    $overlay = ConvertTo-NestedHashtable (Get-Content -LiteralPath 'src-tauri/tauri.release.conf.json' -Raw | ConvertFrom-Json)
    if ($ManualPreview) {
        $overlay.bundle.createUpdaterArtifacts = $false
        if ($PreviewVersion) {
            if ([version]($PreviewVersion.Split('-')[0]) -le [version]$base.version) {
                throw 'PREVIEW_VERSION_MUST_INCREASE'
            }
            $overlay.version = $PreviewVersion
        }
        # update_host embeds this value at compile time.
        $env:QUOTADOCK_UPDATER_PUBLIC_KEY = $null
    } else {
        $overlay.plugins = @{ updater = @{ pubkey = $originalPublicKey.Trim(); requireSignedVersion = $true } }
    }
    if ($authenticodeMode -eq 'sign-command') {
        $overlay.bundle.windows.signCommand = $signCommand
    } elseif ($authenticodeMode -eq 'thumbprint') {
        $overlay.bundle.windows.certificateThumbprint = $certThumbprint
        $overlay.bundle.windows.digestAlgorithm = 'sha256'
        $overlay.bundle.windows.timestampUrl = if ($timestampUrl) { $timestampUrl } else { 'http://timestamp.digicert.com' }
    }
    $output = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
    if ($overlay.bundle -and $overlay.bundle.windows -and $overlay.bundle.windows.nsis -and $overlay.bundle.windows.nsis.installerHooks) {
        $hookPath = [string]$overlay.bundle.windows.nsis.installerHooks
        if (-not [IO.Path]::IsPathRooted($hookPath)) {
            $resolvedHook = (Resolve-Path -LiteralPath (Join-Path $repository (Join-Path 'src-tauri' $hookPath))).Path
            $overlay.bundle.windows.nsis.installerHooks = $resolvedHook
        }
    }
    $overlayPath = Join-Path $output ('overlay-' + [Guid]::NewGuid().ToString('N') + '.json')
    Write-Utf8NoBom $overlayPath ($overlay | ConvertTo-Json -Depth 10)
    $env:CARGO_TARGET_DIR = $targetRoot
    $env:CARGO_BUILD_JOBS = [string]$BuildJobs

    & node scripts/m1/stage-tauri-reader.js
    if ($LASTEXITCODE) { throw 'RELEASE_RENDERER_FAILED' }
    $tauriBin = Join-Path $repository 'node_modules\.bin\tauri.cmd'
    if (-not (Test-Path -LiteralPath $tauriBin)) {
        throw "RELEASE_TAURI_CLI_MISSING:$tauriBin"
    }
    $started = [DateTime]::UtcNow
    & $tauriBin build --ci --bundles nsis --target $target --config $overlayPath -- @CargoArguments
    if ($LASTEXITCODE) { throw 'RELEASE_NSIS_BUILD_FAILED' }
    $bundle = Join-Path $targetRoot "$target/release/bundle/nsis"
    $packages = @(Get-ChildItem -LiteralPath $bundle -Filter '*-setup.exe' -File |
        Where-Object { $_.LastWriteTimeUtc -ge $started })
    if ($packages.Count -ne 1) { throw 'RELEASE_NSIS_ARTIFACT_AMBIGUOUS' }
    $installer = $packages[0]
    if (!$ManualPreview) {
        $signature = Get-Item -LiteralPath ($installer.FullName + '.sig')
        if ($signature.Length -eq 0) { throw 'RELEASE_SIGNATURE_MISSING' }
    }
    $authSig = Get-AuthenticodeSignature -LiteralPath $installer.FullName
    $authStatus = [string]$authSig.Status
    if (($RequireAuthenticode -or $authenticodeConfigured) -and $authStatus -ne 'Valid') {
        throw "RELEASE_AUTHENTICODE_INVALID:$authStatus"
    }
    # Recorded from the Electron v0.1.8 installer during the memory gate.
    # The installer and local receipt may have been pruned from this checkout.
    $receipt = [ordered]@{
        version = if ($PreviewVersion) { $PreviewVersion } else { $base.version }
        identifier = $base.identifier
        installer = $installer.Name
        updateMode = $status.updateMode
        authenticodeMode = $authenticodeMode
        authenticodeStatus = $authStatus
        authenticodeSubject = if ($authSig.SignerCertificate) { $authSig.SignerCertificate.Subject } else { $null }
        authenticodeThumbprint = if ($authSig.SignerCertificate) { $authSig.SignerCertificate.Thumbprint } else { $null }
        authenticodeTimestamped = [bool]($null -ne $authSig.TimeStamperCertificate)
        bytes = $installer.Length
        sha256 = (Get-FileHash -LiteralPath $installer.FullName).Hash.ToLowerInvariant()
        electronBytes = 127434956
        electronSha256 = '372751706f89d6b275629241003c8d9ad93147bc01e95a009165923e4ea11a86'
        sizeGate = $installer.Length -le 15MB
    }
    Write-Utf8NoBom (Join-Path $output 'nsis-receipt.json') ($receipt | ConvertTo-Json)
    if (!$receipt.sizeGate) { throw 'RELEASE_NSIS_SIZE_GATE_FAILED' }
    $delivery = Join-Path $output $installer.Name
    if ((Test-Path -LiteralPath $delivery) -or (Test-Path -LiteralPath ($delivery + '.sig'))) { throw 'RELEASE_DESTINATION_EXISTS' }
    Move-Item -LiteralPath $installer.FullName -Destination $delivery
    $aclLines = (& icacls $delivery 2>$null) -join "`n"
    if ($aclLines -match 'Low Mandatory Level') {
        Remove-Item -LiteralPath $delivery -Force -ErrorAction SilentlyContinue
        throw 'RELEASE_DELIVERY_LOW_INTEGRITY: delivered installer inherited Low Mandatory Level; pass a -TargetDir on the same drive as -OutputDirectory so Move-Item preserves Medium integrity'
    }
    if (!$ManualPreview) {
        Move-Item -LiteralPath $signature.FullName -Destination ($delivery + '.sig')
    }
    $receipt | ConvertTo-Json
} finally {
    $env:QUOTADOCK_UPDATER_PUBLIC_KEY = $originalPublicKey
    if ($overlayPath -and (Test-Path -LiteralPath $overlayPath -PathType Leaf)) {
        Remove-Item -LiteralPath $overlayPath -ErrorAction Stop
    }
    Pop-Location
}
