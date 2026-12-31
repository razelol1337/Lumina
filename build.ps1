$ErrorActionPreference = 'Continue'
$msvc = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207'
$kits = 'C:\Program Files (x86)\Windows Kits\10'
$env:PATH = "$msvc\bin\Hostx64\x64;$env:PATH"
$env:LIB = "$msvc\lib\x64;$kits\Lib\10.0.26100.0\um\x64;$kits\Lib\10.0.26100.0\ucrt\x64"
$env:INCLUDE = "$msvc\include;$kits\Include\10.0.26100.0\um;$kits\Include\10.0.26100.0\shared;$kits\Include\10.0.26100.0\ucrt"
& "$env:USERPROFILE\.cargo\bin\cargo.exe" build --manifest-path glass_src\Cargo.toml --release 2>&1 | ForEach-Object { "$_" }
Write-Output ("EXIT=" + $LASTEXITCODE)
