# Build the command-line tool and install it as `moonowl.exe` in
# %LOCALAPPDATA%\Programs\moonowl-cli, with pdfium.dll beside it, where the
# tool looks for it, and put that folder on the user's PATH. macOS and Linux
# have scripts/install-cli.sh.
#
# A folder of its own, because Windows does not tell `moonowl.exe` and the
# app's `Moonowl.exe` apart, so the two cannot share one. For the same
# reason, `moonowl` runs the app instead if the app's folder comes first on
# the PATH; the app's installers do not put it there.
$ErrorActionPreference = "Stop"
# "Stop" does not cover a program's exit code, so each command is checked.
function Checked {
    & $args[0] @($args | Select-Object -Skip 1)
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
}
# The folder is changed back afterwards, also after a failure, so that the
# shell that ran this is left where it was.
Push-Location (Join-Path $PSScriptRoot "..")
try {
    Checked (Join-Path $PSScriptRoot "pdfium.ps1")
    # Built as moonowl-cli, because it shares the target folder with the app's
    # Moonowl.exe.
    Checked cargo build --release -p moonowl-cli

    $folder = Join-Path $env:LOCALAPPDATA "Programs\moonowl-cli"
    New-Item -ItemType Directory -Force $folder | Out-Null
    # Both files are copied in beside their places first, and only then moved
    # into them, so that the tool is never left beside a pdfium of another
    # version. A file in use cannot be written over or deleted, but it can be
    # renamed, so the old one is set aside under a name no other file has,
    # and deleted once nothing uses it. A name of its own means an old file
    # still in use from an earlier install cannot stop the rename.
    $files = @(
        @("target\release\moonowl-cli.exe", "moonowl.exe"),
        @("pdfium\bin\pdfium.dll", "pdfium.dll")
    )
    foreach ($file in $files) {
        Copy-Item $file[0] (Join-Path $folder "$($file[1]).new") -Force
    }
    foreach ($file in $files) {
        $place = Join-Path $folder $file[1]
        if (Test-Path $place) { Move-Item $place "$place.$([guid]::NewGuid()).old" }
        Move-Item "$place.new" $place -Force
    }
    Get-ChildItem $folder -Filter "*.old" | Remove-Item -Force -ErrorAction SilentlyContinue

    # The PATH is read from the registry as it is written there, with names
    # such as %USERPROFILE% left in. GetEnvironmentVariable would hand them back
    # filled in, and writing that back would fix them for good.
    $environment = Get-Item HKCU:\Environment
    $path = $environment.GetValue("Path", "", "DoNotExpandEnvironmentNames")
    $parts = @($path -split ";" | Where-Object { $_ })
    # A part may name the folder through a variable or end in a backslash, and
    # -eq compares without case, as Windows does.
    $present = $parts | Where-Object {
        [Environment]::ExpandEnvironmentVariables($_).TrimEnd("\") -eq $folder.TrimEnd("\")
    }
    if (-not $present) {
        Set-ItemProperty HKCU:\Environment Path (($parts + $folder) -join ";") -Type ExpandString
        # Setting a variable through .NET tells the running programs, such as
        # Explorer, that the environment changed, so a new terminal sees it.
        [Environment]::SetEnvironmentVariable("MoonowlInstalling", $null, "User")
        Write-Host "Added $folder to your PATH. Open a new terminal to use it."
    }
    Write-Host "Installed $folder\moonowl.exe. Run 'moonowl' in a new terminal."
} finally {
    Pop-Location
}
