# Install Sorrel on Windows. In PowerShell:
#
#   irm https://raw.githubusercontent.com/michaelzdan95-sudo/sorrel/main/install.ps1 | iex
#
# It downloads sorrel.exe from the latest GitHub release, checks it, puts it
# in %USERPROFILE%\.sorrel\bin, and adds that folder to your PATH.
# Optional settings: $env:SORREL_VERSION = "v0.1.0" for a particular release,
# $env:SORREL_HOME for another install folder.
#
# To uninstall, delete %USERPROFILE%\.sorrel and remove it from PATH in
# Settings > System > About > Advanced system settings > Environment Variables.

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

$repo = "michaelzdan95-sudo/sorrel"
$version = if ($env:SORREL_VERSION) { $env:SORREL_VERSION } else { "latest" }
$homeDir = if ($env:SORREL_HOME) { $env:SORREL_HOME } else { Join-Path $HOME ".sorrel" }
$binDir = Join-Path $homeDir "bin"

$target = "x86_64-pc-windows-msvc"   # also runs on Windows on Arm, through emulation
$file = "sorrel-$target.zip"
if ($env:SORREL_DOWNLOAD_BASE) {
    $base = $env:SORREL_DOWNLOAD_BASE
} elseif ($version -eq "latest") {
    $base = "https://github.com/$repo/releases/latest/download"
} else {
    $base = "https://github.com/$repo/releases/download/$version"
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("sorrel-" + [Guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
try {
    Write-Host "Downloading Sorrel ($target)..."
    Invoke-WebRequest "$base/$file" -OutFile (Join-Path $tmp $file) -UseBasicParsing
    Invoke-WebRequest "$base/$file.sha256" -OutFile (Join-Path $tmp "$file.sha256") -UseBasicParsing

    $want = (Get-Content (Join-Path $tmp "$file.sha256") -Raw).Trim().ToLower()
    $got = (Get-FileHash (Join-Path $tmp $file) -Algorithm SHA256).Hash.ToLower()
    if ($want -ne $got) { throw "the download is damaged (its checksum doesn't match); try again" }

    Expand-Archive (Join-Path $tmp $file) -DestinationPath $tmp -Force
    New-Item -ItemType Directory -Force $binDir | Out-Null
    Copy-Item (Join-Path $tmp "sorrel-$target\sorrel.exe") (Join-Path $binDir "sorrel.exe") -Force
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}

$exe = Join-Path $binDir "sorrel.exe"
Write-Host "Installed $(& $exe --version) to $exe"

$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
$parts = if ($userPath) { $userPath -split ";" } else { @() }
if ($parts -notcontains $binDir) {
    $newPath = (@($binDir) + ($parts | Where-Object { $_ })) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $newPath, "User")
    $env:Path = "$binDir;$env:Path"
    Write-Host "Added $binDir to your PATH."
}
Write-Host ""
Write-Host "Done! Try it: sorrel help   (open a new terminal if 'sorrel' isn't found)"
