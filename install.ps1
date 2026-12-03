$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$repo = 'pstwh/sooth'
$version = $env:SOOTH_VERSION
$package = $env:SOOTH_PACKAGE
$installDir = if ($env:SOOTH_INSTALL_DIR) { $env:SOOTH_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\sooth' }
$shortcutDir = if ($env:SOOTH_SHORTCUT_DIR) { $env:SOOTH_SHORTCUT_DIR } else { Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs' }

if (-not [Environment]::Is64BitOperatingSystem) {
    throw 'sooth: only 64-bit Windows is supported'
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("sooth-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null

try {
    if (-not $package) {
        if (-not $version) {
            $release = Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest"
            $version = $release.tag_name.TrimStart('v')
        }
        $name = "sooth-$version-windows-x86_64"
        $url = "https://github.com/$repo/releases/download/v$version/$name.zip"
        Write-Host "Downloading $name"
        $package = Join-Path $tmp "$name.zip"
        Invoke-WebRequest $url -OutFile $package -UseBasicParsing
        $checksumFile = "$package.sha256"
        Invoke-WebRequest "$url.sha256" -OutFile $checksumFile -UseBasicParsing
        $expected = ((Get-Content $checksumFile -Raw).Trim() -split '\s+')[0]
        $actual = (Get-FileHash $package -Algorithm SHA256).Hash
        if ($actual -ne $expected) {
            throw "sooth: checksum mismatch (expected $expected, got $actual)"
        }
    }

    $extracted = Join-Path $tmp 'package'
    Expand-Archive $package -DestinationPath $extracted
    $root = Get-ChildItem $extracted -Directory | Select-Object -First 1
    if (-not $root) {
        throw 'sooth: empty package'
    }

    if (Get-Process sooth -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$installDir*" }) {
        throw 'sooth: close sooth before installing'
    }
    if (Test-Path $installDir) {
        Remove-Item $installDir -Recurse -Force
    }
    New-Item -ItemType Directory -Path $installDir -Force | Out-Null
    Copy-Item (Join-Path $root.FullName '*') $installDir -Recurse -Force

    New-Item -ItemType Directory -Path $shortcutDir -Force | Out-Null
    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut((Join-Path $shortcutDir 'sooth.lnk'))
    $shortcut.TargetPath = Join-Path $installDir 'sooth.exe'
    $shortcut.WorkingDirectory = $installDir
    $shortcut.Save()

    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not (($userPath -split ';') -contains $installDir)) {
        [Environment]::SetEnvironmentVariable('Path', (@($userPath, $installDir) | Where-Object { $_ }) -join ';', 'User')
    }

    Write-Host "Installed sooth in $installDir"
}
finally {
    Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
