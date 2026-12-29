# sgit installer for Windows (PowerShell).
#   irm https://raw.githubusercontent.com/rds9dev/sgit/main/install.ps1 | iex
# Pin a version:  $env:SGIT_VERSION = "v1.0.0"; irm ... | iex
# Install dir:    $env:SGIT_INSTALL_DIR = "C:\tools\sgit"
$ErrorActionPreference = "Stop"

$repo = "rds9dev/sgit"
$asset = "sgit-x86_64-pc-windows-msvc.tar.gz"
$version = if ($env:SGIT_VERSION) { $env:SGIT_VERSION } else { "latest" }
$binDir = if ($env:SGIT_INSTALL_DIR) {
    $env:SGIT_INSTALL_DIR
} else {
    Join-Path $env:LOCALAPPDATA "Programs\sgit"
}

if (-not [Environment]::Is64BitOperatingSystem) {
    throw "sgit releases are 64-bit only."
}
if ($version -ne "latest") {
    if (-not $version.StartsWith("v")) { $version = "v$version" }
    if ($version -notmatch '^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.+-]+)?$') {
        throw "invalid version: $version (example: v1.0.0)"
    }
    $baseUrl = "https://github.com/$repo/releases/download/$version"
} else {
    $baseUrl = "https://github.com/$repo/releases/latest/download"
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("sgit-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "Downloading sgit..."
    $archive = Join-Path $tmp $asset
    Invoke-WebRequest -Uri "$baseUrl/$asset" -OutFile $archive -UseBasicParsing

    # Checksum: verify when SHA256SUMS exists; a 404 means an old
    # release without one (warn and continue, HTTPS still checked).
    $sumsPath = Join-Path $tmp "SHA256SUMS"
    try {
        Invoke-WebRequest -Uri "$baseUrl/SHA256SUMS" -OutFile $sumsPath -UseBasicParsing
    } catch {
        if ($_.Exception.Response -and $_.Exception.Response.StatusCode.value__ -eq 404) {
            Write-Warning "SHA256SUMS not found (old release). Continuing without checksum verification."
            Remove-Item $sumsPath -ErrorAction SilentlyContinue
        } else {
            throw
        }
    }
    if (Test-Path $sumsPath) {
        $line = Get-Content $sumsPath | Where-Object { $_ -match "\s\*?$([regex]::Escape($asset))$" } | Select-Object -First 1
        if (-not $line) { throw "SHA256SUMS has no entry for $asset. Aborting." }
        $expected = ($line -split '\s+')[0].ToLowerInvariant()
        $actual = (Get-FileHash -Algorithm SHA256 -Path $archive).Hash.ToLowerInvariant()
        if ($actual -ne $expected) { throw "Checksum mismatch. Aborting." }
        Write-Host "Checksum OK"
    }

    # Only expected members, no links: check names AND types
    # before extracting (same checks as install.sh/update).
    $members = & tar -tzf $archive
    if ($LASTEXITCODE -ne 0) { throw "Could not read archive." }
    $verbose = & tar -tvzf $archive
    if ($LASTEXITCODE -ne 0) { throw "Could not read archive." }
    if (@($members).Count -ne @($verbose).Count) { throw "Archive listing mismatch." }
    foreach ($member in $members) {
        if ($member -notin @("sgit.exe", "./sgit.exe", "README.md", "./README.md", "README_JP.md", "./README_JP.md", "LICENSE", "./LICENSE", ".", "./")) {
            throw "Unexpected file in archive: $member"
        }
    }
    if (@($members | Select-Object -Unique).Count -ne @($members).Count) {
        throw "Duplicate file in archive."
    }
    foreach ($line in $verbose) {
        if (-not ($line.StartsWith("-") -or $line.StartsWith("d"))) {
            throw "Non-regular file in archive: $line"
        }
    }
    $extract = Join-Path $tmp "extract"
    New-Item -ItemType Directory -Path $extract | Out-Null
    & tar -xzf $archive -C $extract
    if ($LASTEXITCODE -ne 0) { throw "Could not extract archive." }
    $binary = Join-Path $extract "sgit.exe"
    $binaryItem = Get-Item $binary -ErrorAction SilentlyContinue
    if (-not $binaryItem) { throw "Archive has no sgit.exe." }
    if ($binaryItem.LinkType -or ($binaryItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Archive sgit.exe is a link, not a regular file."
    }

    New-Item -ItemType Directory -Force -Path $binDir | Out-Null
    $dest = Join-Path $binDir "sgit.exe"
    $destItem = Get-Item $dest -ErrorAction SilentlyContinue
    if ($destItem -and ($destItem.LinkType -or ($destItem.Attributes -band [IO.FileAttributes]::ReparsePoint))) {
        # Never copy through a pre-planted link.
        Remove-Item $dest -Force
        $destItem = $null
    }
    if (Test-Path $dest) {
        # A running sgit.exe cannot be overwritten; move it aside.
        $old = Join-Path $binDir "sgit.exe.old"
        Remove-Item $old -ErrorAction SilentlyContinue
        Move-Item $dest $old -ErrorAction SilentlyContinue
    }
    Copy-Item $binary $dest -Force
    Remove-Item (Join-Path $binDir "sgit.exe.old") -ErrorAction SilentlyContinue
    Write-Host "Installed: $dest"

    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if (($userPath -split ';') -notcontains $binDir) {
        [Environment]::SetEnvironmentVariable("Path", "$userPath;$binDir", "User")
        $env:Path = "$env:Path;$binDir"
        Write-Host "Added $binDir to your user PATH (new terminals pick it up)."
    }

    & $dest --version
    if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
        Write-Warning "git not found. sgit needs git."
    }
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) {
        Write-Warning "gh not found. GitHub features (init/pr/issue) need gh auth login."
    }
    Write-Host "Done. Run 'sgit setup' first (it also starts automatically on first use), then 'sgit go'."
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
