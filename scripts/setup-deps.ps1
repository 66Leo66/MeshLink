param(
    [switch]$Clean,
    [switch]$SkipWintun
)

$ErrorActionPreference = "Stop"

$RootDir = Split-Path -Parent $PSScriptRoot
$DepsDir = Join-Path $RootDir ".deps"
$PatchesDir = Join-Path $RootDir "patches"

$EasyTierTag = "v2.7.2"
$VntTag = "v2.0.13"
$WintunUrl = "https://www.wintun.net/builds/wintun-0.14.1.zip"
$WintunZipSha256 = "07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51"
$WintunDllSha256 = "e5da8447dc2c320edc0fc52fa01885c103de8c118481f683643cacc3220dafce"

New-Item -ItemType Directory -Force -Path $DepsDir | Out-Null

function Clone-AndPatch {
    param(
        [string]$Name,
        [string]$Url,
        [string]$Tag,
        [string]$PatchFile
    )
    $Dest = Join-Path $DepsDir $Name
    if ($Clean -and (Test-Path $Dest)) {
        Write-Host "Removing $Dest for clean setup..."
        Remove-Item -Recurse -Force $Dest
    }

    if (-not (Test-Path (Join-Path $Dest ".git"))) {
        Write-Host "Cloning $Name @ $Tag..."
        git clone --depth 1 --branch $Tag $Url $Dest
        if ($LASTEXITCODE -ne 0) { throw "git clone failed for $Name" }
    } else {
        Write-Host "$Name already cloned at $Dest."
        git -C $Dest checkout -- .
        git -C $Dest clean -fd
    }

    if (Test-Path $PatchFile) {
        Write-Host "Applying patch $PatchFile to $Name..."
        git -C $Dest apply --check $PatchFile
        if ($LASTEXITCODE -ne 0) { throw "git apply --check failed for $PatchFile" }
        git -C $Dest apply $PatchFile
        if ($LASTEXITCODE -ne 0) { throw "git apply failed for $PatchFile" }
    } else {
        Write-Host "No patch file found at $PatchFile (skipping)."
    }
}

Clone-AndPatch -Name "EasyTier" -Url "https://github.com/EasyTier/EasyTier.git" -Tag $EasyTierTag -PatchFile (Join-Path $PatchesDir "easytier-$EasyTierTag-relay-blacklist.patch")
Clone-AndPatch -Name "vnt" -Url "https://github.com/vnt-dev/vnt.git" -Tag $VntTag -PatchFile (Join-Path $PatchesDir "vnt-$VntTag-relay-blacklist.patch")

if (-not $SkipWintun) {
    $WintunDir = Join-Path $DepsDir "wintun\amd64"
    $WintunDll = Join-Path $WintunDir "wintun.dll"
    $NeedDownload = $true
    if (Test-Path $WintunDll) {
        $Actual = (Get-FileHash -Algorithm SHA256 $WintunDll).Hash.ToLowerInvariant()
        if ($Actual -eq $WintunDllSha256) {
            Write-Host "wintun.dll already present and verified."
            $NeedDownload = $false
        }
    }

    if ($NeedDownload) {
        Write-Host "Downloading official wintun-0.14.1.zip..."
        $TmpZip = Join-Path ([System.IO.Path]::GetTempPath()) ("wintun-" + [System.Guid]::NewGuid().ToString() + ".zip")
        $TmpExtract = Join-Path ([System.IO.Path]::GetTempPath()) ("wintun-" + [System.Guid]::NewGuid().ToString())
        try {
            Invoke-WebRequest -Uri $WintunUrl -OutFile $TmpZip
            $ZipHash = (Get-FileHash -Algorithm SHA256 $TmpZip).Hash.ToLowerInvariant()
            if ($ZipHash -ne $WintunZipSha256) {
                throw "wintun zip SHA-256 mismatch: expected $WintunZipSha256, got $ZipHash"
            }
            Expand-Archive -Path $TmpZip -DestinationPath $TmpExtract -Force
            New-Item -ItemType Directory -Force -Path $WintunDir | Out-Null
            Copy-Item -Path (Join-Path $TmpExtract "wintun\bin\amd64\wintun.dll") -Destination $WintunDll -Force
            $DllHash = (Get-FileHash -Algorithm SHA256 $WintunDll).Hash.ToLowerInvariant()
            if ($DllHash -ne $WintunDllSha256) {
                throw "wintun.dll SHA-256 mismatch: expected $WintunDllSha256, got $DllHash"
            }
            Write-Host "Verified $WintunDll."
        } finally {
            Remove-Item -Force -ErrorAction SilentlyContinue $TmpZip
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $TmpExtract
        }
    }
}

Write-Host "Done setting up MeshLink dependencies."
