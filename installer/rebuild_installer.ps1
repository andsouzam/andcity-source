param(
    [string]$ReleaseTag = "",
    [string]$DarnerRepo = (Split-Path $PSScriptRoot -Parent),
    [string]$ReferenceInstall = "$env:LOCALAPPDATA\AndCity",
    [string]$HomesteadModsDir = "$env:LOCALAPPDATA\AndCity\mods",
    [string]$OutputExe = (Join-Path $PSScriptRoot "out\GTAVI-ClickAndPlay-Setup.exe"),
    [string]$PrebuiltDarnerDir = "",
    [string]$Repo = "andsouzam/gtavi-releases",
    [switch]$IncludeExternalInPatch,
    [switch]$AllowExistingTag
)

$ErrorActionPreference = "Stop"
$pkgDir = $PSScriptRoot
$stage = Join-Path $pkgDir "_stage_build"
$patchStage = Join-Path $pkgDir "_stage_patch"
$outDir = Join-Path $pkgDir "out"
$pbNative = Join-Path $pkgDir "_pb_native"
$pbDarner = Join-Path $pkgDir "_pb_darner"

function Get-KnownReleaseTags([string]$LocalRepo, [string]$GitHubRepo) {
    $tags = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)
    try {
        $localTags = & git -C $LocalRepo tag -l "v*" 2>$null
        if ($LASTEXITCODE -eq 0) {
            foreach ($t in $localTags) {
                $trimmed = "$t".Trim()
                if ($trimmed) { [void]$tags.Add($trimmed) }
            }
        }
    } catch {}
    $hdr = @{ "User-Agent" = "gtavi-rebuild-installer"; Accept = "application/vnd.github+json" }
    foreach ($endpoint in @(
        "https://api.github.com/repos/$GitHubRepo/releases?per_page=30",
        "https://api.github.com/repos/$GitHubRepo/tags?per_page=30"
    )) {
        try {
            $resp = Invoke-RestMethod -Uri $endpoint -Headers $hdr -Method Get -TimeoutSec 8
            foreach ($item in @($resp)) {
                $name = if ($item.tag_name) { "$($item.tag_name)" } else { "$($item.name)" }
                $name = $name.Trim()
                if ($name) { [void]$tags.Add($name) }
            }
        } catch {}
    }
    return $tags
}

function Resolve-NextDailyTag([System.Collections.Generic.HashSet[string]]$ExistingTags) {
    $prefix = "v{0:yyyy.MM.dd}." -f (Get-Date)
    $maxSeq = 0
    foreach ($t in $ExistingTags) {
        if ($t.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            $suffix = $t.Substring($prefix.Length)
            $num = 0
            if ([int]::TryParse($suffix, [ref]$num) -and $num -gt $maxSeq) {
                $maxSeq = $num
            }
        }
    }
    return ("{0}{1:D2}" -f $prefix, ($maxSeq + 1))
}

$knownTags = Get-KnownReleaseTags -LocalRepo $DarnerRepo -GitHubRepo $Repo
if ([string]::IsNullOrWhiteSpace($ReleaseTag)) {
    $ReleaseTag = Resolve-NextDailyTag -ExistingTags $knownTags
    Write-Host "[0/6] ReleaseTag nao informado; selecionada automaticamente a proxima tag livre: $ReleaseTag"
} else {
    $ReleaseTag = $ReleaseTag.Trim()
    if (-not $AllowExistingTag -and $knownTags.Contains($ReleaseTag)) {
        $suggested = Resolve-NextDailyTag -ExistingTags $knownTags
        throw "ABORTED: a tag '$ReleaseTag' ja existe no GitHub/Git ($Repo). Use uma tag nova (sugestao: $suggested) ou passe -AllowExistingTag apenas para builds locais de teste."
    }
}

New-Item -ItemType Directory -Force -Path $outDir | Out-Null

# Build GTAVI.exe / setup.exe / pack_installer.exe as universal baseline x86-64 so the
# installer/launcher starts reliably on any 64-bit Windows PC.
Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
$env:GTAVI_RELEASE_TAG = $ReleaseTag
$env:DARNER_BUILD_ID = $ReleaseTag

Write-Host "[1/6] Testando e compilando GTAVI.exe, setup.exe e pack_installer.exe ($ReleaseTag)..."
Push-Location $pkgDir
cargo test --offline
if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
cargo build --release --offline
if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
Pop-Location

if ($PrebuiltDarnerDir -and (Test-Path (Join-Path $PrebuiltDarnerDir "darner.exe"))) {
    Write-Host "[2/6] Reutilizando binarios x86-64-v3 pre-compilados de $PrebuiltDarnerDir..."
    New-Item -ItemType Directory -Force -Path (Join-Path $pbNative "release"), (Join-Path $pbDarner "release") | Out-Null
    Copy-Item (Join-Path $PrebuiltDarnerDir "darner_native.dll") (Join-Path $pbNative "release\darner_native.dll") -Force
    Copy-Item (Join-Path $PrebuiltDarnerDir "darner-native.exe") (Join-Path $pbNative "release\darner-native.exe") -Force
    Copy-Item (Join-Path $PrebuiltDarnerDir "darner.exe") (Join-Path $pbDarner "release\darner.exe") -Force
} else {
    Write-Host "[2/6] Compilando binarios x86-64-v3 (AVX2/FMA/BMI2) do AndCity Native..."
    $env:RUSTFLAGS = "-C target-cpu=x86-64-v3"
    $env:DARNER_ICON = Join-Path $pkgDir "gtavi.ico"
    Push-Location (Join-Path $DarnerRepo "native")
    cargo build --release --offline --lib --bin darner-native -p darner-native --target-dir $pbNative
    if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
    Pop-Location

    $env:DARNER_D3D12_DIR = Join-Path $ReferenceInstall "D3D12"
    $env:DARNER_NATIVE_DIR = Join-Path $pbNative "release"
    $env:DARNER_NATIVE_LIST = Join-Path $ReferenceInstall "native\render.pipelines"
    Push-Location $DarnerRepo
    cargo build --release --offline -p darner --target-dir $pbDarner
    if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
    Pop-Location
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
}

Write-Host "[3/6] Preparando staging completo ($OutputExe) e patch de atualizacao..."
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
if (Test-Path $patchStage) { Remove-Item $patchStage -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $stage "native"), (Join-Path $patchStage "native") | Out-Null

foreach ($dir in @($stage, $patchStage)) {
    Copy-Item (Join-Path $pbDarner "release\darner.exe") (Join-Path $dir "darner.exe") -Force
    Copy-Item (Join-Path $pbNative "release\darner_native.dll") (Join-Path $dir "native\darner_native.dll") -Force
    Copy-Item (Join-Path $pbNative "release\darner-native.exe") (Join-Path $dir "native\darner-native.exe") -Force
    Copy-Item (Join-Path $pkgDir "target\release\GTAVI.exe") (Join-Path $dir "GTAVI.exe") -Force
    if (Test-Path (Join-Path $pkgDir "LEIA-ME.txt")) {
        Copy-Item (Join-Path $pkgDir "LEIA-ME.txt") (Join-Path $dir "LEIA-ME.txt") -Force
    }
    Copy-Item (Join-Path $ReferenceInstall "SDL3.dll") (Join-Path $dir "SDL3.dll") -Force
    $mapPak = Join-Path $ReferenceInstall "native\leonida_map.pak"
    if (Test-Path $mapPak) {
        Copy-Item $mapPak (Join-Path $dir "native\leonida_map.pak") -Force
    }
    [System.IO.File]::WriteAllText((Join-Path $dir "version.txt"), "$ReleaseTag`n", [System.Text.UTF8Encoding]::new($false))
    $obsoleteSrc = Join-Path $pkgDir "obsolete-files.txt"
    if (Test-Path $obsoleteSrc) {
        Copy-Item $obsoleteSrc (Join-Path $dir ".andcity-remove.txt") -Force
    }
}

$externalDirs = @("D3D12", "dlss", "dlss-int8", "dlss5-compat", "fsr", "mfg", "streamline", "xess")
foreach ($staticDir in $externalDirs) {
    $src = Join-Path $ReferenceInstall $staticDir
    if (Test-Path $src) {
        Copy-Item $src (Join-Path $stage $staticDir) -Recurse -Force
        if ($IncludeExternalInPatch -or $staticDir -in @("dlss5-compat", "mfg")) {
            Copy-Item $src (Join-Path $patchStage $staticDir) -Recurse -Force
        }
    }
}
# Ensure dlss/nvngx_dlssg.dll is present in both full setup and incremental update patches
# so RTX 40/50 and DLSSG users never get prompted to download NVIDIA SDKs from GitHub.
$dlssgSrc = Join-Path $ReferenceInstall "dlss\nvngx_dlssg.dll"
if (-not (Test-Path $dlssgSrc)) {
    $dlssgSrc = Join-Path $ReferenceInstall "streamline\nvngx_dlssg.dll"
}
if (Test-Path $dlssgSrc) {
    foreach ($dir in @($stage, $patchStage)) {
        $dlssOut = Join-Path $dir "dlss"
        New-Item -ItemType Directory -Force -Path $dlssOut | Out-Null
        Copy-Item $dlssgSrc (Join-Path $dlssOut "nvngx_dlssg.dll") -Force
    }
}

# Ensure zero personal configs, saves, profiles, or user coop settings ever ship:
# copy only the clean repo default truekeys.ini (never from $ReferenceInstall\home\).
$repoTrueKeys = Join-Path $DarnerRepo "native\truekeys\config\truekeys.ini"
if (Test-Path $repoTrueKeys) {
    New-Item -ItemType Directory -Force -Path (Join-Path $stage "home") | Out-Null
    Copy-Item $repoTrueKeys (Join-Path $stage "home\truekeys.ini") -Force
}

# Bundle Homestead native mod cleanly without user saves, ledgers, profile or lock files
if (Test-Path (Join-Path $HomesteadModsDir "homestead.dll")) {
    foreach ($dir in @($stage, $patchStage)) {
        $mDir = Join-Path $dir "mods"
        $hsDir = Join-Path $mDir "Homestead"
        New-Item -ItemType Directory -Force -Path $hsDir | Out-Null
        Copy-Item (Join-Path $HomesteadModsDir "homestead.dll") (Join-Path $mDir "homestead.dll") -Force
        Copy-Item (Join-Path $HomesteadModsDir "Homestead\*") $hsDir -Recurse -Force
        foreach ($pattern in @("homestead-layout.*", "homestead-ledger.*", "homestead-profile.*", "homestead-settings.*", "homestead-pets.*", "homestead-farm.*", "homestead-partner.*", "homestead-offers.*", "homestead-vehicles.*", "homestead-lamps.*", "homestead-parked.*", "*.lock", "*.log", "profile.txt")) {
            Get-ChildItem $hsDir -Filter $pattern -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
        }
    }
}

if (Test-Path (Join-Path $stage "dlss-int8\dlssg_sm86")) {
    Remove-Item (Join-Path $stage "dlss-int8\dlssg_sm86") -Recurse -Force -ErrorAction SilentlyContinue
}
Get-ChildItem $stage -Include "*.log","*.lock" -Recurse -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue

# Strict pre-pack privacy/cleanliness audit on BOTH full Setup stage and incremental update patch.
$forbiddenPattern = '(^|/)(saves|saves-backup[^/]*|profiles|storage|temp|online|achievements)/|(settings\.ini|menu_style\.ini|profiles\.txt|profiles-meta\.ini|active-profile\.txt|dlss5\.ini|darner-settings-export\.ini|bindings\.ini|avatar-512\.bgra|game-path\.txt|profile\.txt|crashes\.log)$|homestead-(layout|ledger|profile|settings|pets|farm|partner|offers|vehicles|lamps|parked)\.'
foreach ($dir in @($stage, $patchStage)) {
    $leaked = Get-ChildItem $dir -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
        $_.FullName.Substring($dir.Length + 1).Replace('\', '/')
    } | Where-Object { $_ -match $forbiddenPattern }
    if ($leaked) {
        throw "ABORTED: leaked personal/save/config files in $($dir): $($leaked -join ', ')"
    }
}

Write-Host "[4/6] Empacotando $OutputExe..."
& (Join-Path $pkgDir "target\release\pack_installer.exe") `
    (Join-Path $pkgDir "target\release\setup.exe") `
    $stage `
    $OutputExe
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[5/6] Empacotando pacote incremental GTAVI-Update.zip..."
$updateZip = Join-Path $outDir "GTAVI-Update.zip"
& (Join-Path $pkgDir "target\release\pack_installer.exe") --zip $patchStage $updateZip
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zCheck = [System.IO.Compression.ZipFile]::OpenRead($updateZip)
try {
    $badSaves = $zCheck.Entries | Where-Object { $_.FullName -match $forbiddenPattern }
    if ($badSaves) {
        throw "ABORTED: found leaked save/config/profile files in GTAVI-Update.zip: $($badSaves.FullName -join ', ')"
    }
    if (-not ($zCheck.Entries | Where-Object { $_.FullName -ieq 'dlss5-compat/nvngx_dlssnr.dll' })) {
        throw "ABORTED: dlss5-compat/nvngx_dlssnr.dll missing in package"
    }
    if (-not ($zCheck.Entries | Where-Object { $_.FullName -ieq 'dlss/nvngx_dlssg.dll' })) {
        throw "ABORTED: dlss/nvngx_dlssg.dll missing in package"
    }
    if (-not ($zCheck.Entries | Where-Object { $_.FullName -ieq 'native/leonida_map.pak' })) {
        throw "ABORTED: native/leonida_map.pak missing in package"
    }
    if (-not ($zCheck.Entries | Where-Object { $_.FullName -ieq '.andcity-remove.txt' })) {
        throw "ABORTED: .andcity-remove.txt missing in package"
    }
} finally {
    $zCheck.Dispose()
}

Write-Host "[6/6] Gerando SHA256SUMS.txt e limpando pastas temporarias..."
$hZip = (Get-FileHash $updateZip -Algorithm SHA256).Hash.ToLowerInvariant()
$hExe = (Get-FileHash $OutputExe -Algorithm SHA256).Hash.ToLowerInvariant()
$exeName = [System.IO.Path]::GetFileName($OutputExe)
$sumsContent = "$hZip  GTAVI-Update.zip`n$hExe  $exeName`n"
[System.IO.File]::WriteAllText((Join-Path $outDir "SHA256SUMS.txt"), $sumsContent, [System.Text.UTF8Encoding]::new($false))

Remove-Item $stage, $patchStage, $pbNative, $pbDarner -Recurse -Force -ErrorAction SilentlyContinue
Get-Content (Join-Path $outDir "SHA256SUMS.txt")
Get-Item $updateZip, $OutputExe | Select-Object Name, @{N='Size_MB';E={[math]::Round($_.Length/1MB, 2)}} | Format-Table -AutoSize
