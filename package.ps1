# Run in PowerShell 7 from a Windows x64 MSVC development environment.
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
$previousMode = $env:SONORA_PACKAGED
try {
    $metadata = cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Could not read Cargo metadata' }
    $release = ($metadata.packages | Where-Object name -eq 'sonora').version
    if (!$release) { throw 'Missing Sonora version' }
    cargo run --release --locked --example icons
    if ($LASTEXITCODE) { throw 'Icon generation failed' }

    $tree = cargo tree --locked --offline --prefix none --format "{p}|{l}" -e normal --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE) { throw 'Could not list dependencies' }
    $packages = $tree | ForEach-Object { $_ -replace ' \(\*\)$','' } | Sort-Object -Unique
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    $sources = Get-ChildItem -Directory -LiteralPath (Join-Path $cargoHome 'registry/src')
    $notices = [Text.StringBuilder]::new()
    [void]$notices.AppendLine([IO.File]::ReadAllText("$PSScriptRoot/LICENSE"))
    [void]$notices.AppendLine("Sonora - third-party packages and notices")
    $texts = @{}
    foreach ($package in $packages) {
        if ($package -notmatch '^([\w-]+) v([^ |]+)\|(.+)$') { continue }
        $crate = $Matches[1]
        $version = $Matches[2]
        [void]$notices.AppendLine($package)
        $source = $sources | ForEach-Object {Join-Path $_.FullName "$crate-$version"} |
            Where-Object {Test-Path -LiteralPath $_} | Select-Object -First 1
        if (!$source) { throw "Missing source $crate" }
        $files = @(Get-ChildItem -LiteralPath $source -File | Where-Object Name -Match '^(li[cs]en[cs]e|notice|copyright|copying)([._-].*)?$')
        if ($crate -eq 'opusic-sys') { $files += Get-Item -LiteralPath "$source/opus/COPYING" }
        foreach ($file in $files) {
            $body = [IO.File]::ReadAllText($file.FullName).Trim()
            if (!$body) {continue}
            if (!$texts.ContainsKey($body)) { $texts[$body] = [Collections.Generic.List[string]]::new() }
            $texts[$body].Add("$crate $version / " + [IO.Path]::GetRelativePath($source,$file.FullName))
        }
    }
    foreach ($entry in ($texts.GetEnumerator() | Sort-Object {$_.Value[0]})) {
        [void]$notices.AppendLine().AppendLine('----------------------------------').AppendLine(($entry.Value -join ', ')).AppendLine($entry.Key)
    }
    New-Item -ItemType Directory -Force -Path 'target' | Out-Null
    [IO.File]::WriteAllText("$PSScriptRoot/target/sonora-licenses.txt",$notices.ToString())
    $env:SONORA_PACKAGED = '1'
    cargo test --release --locked
    if ($LASTEXITCODE) { throw 'Tests failed' }
    cargo build --locked --release
    if ($LASTEXITCODE) { throw 'Build failed' }

    $apps = [ordered]@{ client = 'Sonora'; server = 'Sonora Server' }
    foreach ($bin in $apps.Keys) {
        $name = $apps[$bin]
        $dir = "$PSScriptRoot/portable/$name"
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        $exe = "$dir/$name.exe"
        Copy-Item -LiteralPath "$($metadata.target_directory)/release/$bin.exe" -Destination $exe -Force
        $text = & $exe --licenses | Out-String
        if ($LASTEXITCODE -or $text.Trim().Replace("`r`n","`n") -cne $notices.ToString().Trim().Replace("`r`n","`n")) {
            throw "License resource mismatch in $name"
        }
        # Package only the executable, never the contents of a used data directory.
        $path = "$PSScriptRoot/$name $release.zip"
        $temp = "$path.$PID.tmp"
        $zip = [IO.Compression.ZipFile]::Open($temp,'Create')
        try {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$exe,"$name/$name.exe")
        } finally { $zip.Dispose() }
        [IO.File]::Move($temp,$path,$true)
        Get-FileHash -LiteralPath $path
    }
} finally {
    $env:SONORA_PACKAGED = $previousMode
    Pop-Location
}
