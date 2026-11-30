# Cek alat build GogoJarvis di Windows, lalu set LIBCLANG_PATH kalau LLVM ketemu.
# Jalankan: npm run cek   (atau: powershell -ExecutionPolicy Bypass -File scripts\cek-build.ps1)

$kurang = @()

function Tulis($ok, $nama, $info) {
    if ($ok) {
        Write-Host "  [OK]     $nama  $info" -ForegroundColor Green
    } else {
        Write-Host "  [KURANG] $nama  $info" -ForegroundColor Yellow
    }
}

Write-Host ""
Write-Host "Cek alat build GogoJarvis" -ForegroundColor Cyan
Write-Host ""

# 1. Rust dengan toolchain MSVC
$rust = Get-Command cargo -ErrorAction SilentlyContinue
if ($rust) {
    $tc = (& rustup show active-toolchain 2>$null) -join ' '
    if ($tc -match 'msvc') {
        Tulis $true "Rust" $tc
    } else {
        Tulis $false "Rust" "toolchain aktif bukan MSVC ($tc)"
        $kurang += "rustup default stable-x86_64-pc-windows-msvc"
    }
} else {
    Tulis $false "Rust" "cargo tidak ditemukan"
    $kurang += "winget install Rustlang.Rustup"
}

# 2. Visual Studio Build Tools (C++)
$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$vc = $null
if (Test-Path $vswhere) {
    $vc = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
}
if ($vc) {
    Tulis $true "MSVC C++" $vc
} else {
    Tulis $false "MSVC C++" "Visual Studio Build Tools dengan workload C++ belum terpasang"
    $kurang += 'winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"'
}

# 3. CMake (membangun whisper.cpp)
$cmake = Get-Command cmake -ErrorAction SilentlyContinue
if ($cmake) {
    Tulis $true "CMake" $cmake.Source
} else {
    Tulis $false "CMake" "tidak ditemukan di PATH"
    $kurang += "winget install Kitware.CMake   (atau: scoop install cmake)"
}

# 4. LLVM / libclang (bindgen untuk whisper-rs)
$calon = @()
if ($env:LIBCLANG_PATH) { $calon += $env:LIBCLANG_PATH }
$calon += (Join-Path $env:ProgramFiles "LLVM\bin")
if ($env:SCOOP) { $calon += (Join-Path $env:SCOOP "apps\llvm\current\bin") }
$calon += (Join-Path $env:USERPROFILE "scoop\apps\llvm\current\bin")
$libclang = $null
foreach ($d in $calon) {
    if ($d -and (Test-Path (Join-Path $d "libclang.dll"))) { $libclang = $d; break }
}
if ($libclang) {
    if ($env:LIBCLANG_PATH -ne $libclang) {
        [Environment]::SetEnvironmentVariable("LIBCLANG_PATH", $libclang, "User")
        $env:LIBCLANG_PATH = $libclang
        Tulis $true "libclang" "$libclang  (LIBCLANG_PATH diset, buka terminal baru)"
    } else {
        Tulis $true "libclang" $libclang
    }
} else {
    Tulis $false "libclang" "libclang.dll tidak ditemukan"
    $kurang += "winget install LLVM.LLVM   (atau: scoop install llvm), lalu jalankan skrip ini lagi"
}

# 5. Node.js (Tauri CLI)
$node = Get-Command node -ErrorAction SilentlyContinue
if ($node) {
    Tulis $true "Node.js" (& node --version)
} else {
    Tulis $false "Node.js" "tidak ditemukan"
    $kurang += "winget install OpenJS.NodeJS.LTS"
}

Write-Host ""
if ($kurang.Count -eq 0) {
    Write-Host "Semua siap. Jalankan: npm install; npm run dev" -ForegroundColor Green
} else {
    Write-Host "Pasang yang kurang, lalu tutup dan buka lagi terminal:" -ForegroundColor Yellow
    foreach ($k in $kurang) { Write-Host "  $k" }
    exit 1
}
