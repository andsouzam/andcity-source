param(
    [Parameter(Mandatory=$true)][string]$ReleaseTag,
    [string]$Title = "",
    [string]$Notes = "",
    [string]$Repo = "andsouzam/gtavi-releases",
    [string]$SetupExe = (Join-Path $PSScriptRoot "out\GTAVI-ClickAndPlay-Setup.exe")
)

$ErrorActionPreference = "Stop"
$pkgDir = $PSScriptRoot
$outDir = Join-Path $pkgDir "out"
$updateZip = Join-Path $outDir "GTAVI-Update.zip"
$sumsFile = Join-Path $outDir "SHA256SUMS.txt"

foreach ($f in @($updateZip, $sumsFile, $SetupExe)) {
    if (-not (Test-Path $f)) { throw "Asset ausente: $f" }
}

if (-not $Title) { $Title = "GTAVI (AndCity) $ReleaseTag" }
if (-not $Notes) {
    $Notes = @"
Atualizacao $ReleaseTag do GTAVI (AndCity):
- **Controles Mouse & Teclado (TrueKeys):**
  - Corrigido o travamento da camera no mouse e do scroll ao segurar **`Z`** (`SELECT_RADAR_MODE`) para selecionar objetivos/marcacoes: agora e possivel mover a visao normalmente sem precisar soltar o `Z`, e o scroll nao troca armas acidentalmente sobre os cards.
- **Mapa de Leonida (Tela Cheia & F1 > Mapa):**
  - Adicionado **agrupamento (clustering)** com bolhas numeradas (`12`, `340`, `1.2k`) no zoom distante (igual ao mapa web) — clicar ou pressionar `[A]` sobre um grupo aproxima direto na regiao.
  - Adicionado indice espacial `64x64`, exibicao apenas dos marcadores realmente visiveis/proximos com zoom aplicado e otimizacao na rasterizacao para eliminar lentidao e travamentos ao navegar/dar zoom.
- **Nucleo & Portes Seletivos do Tequila `v0.8.2` (foco NVIDIA):**
  - **Transicao suave de arvores (`tree_fade`):** crossfade estendido de 5 m para 10 m entre imposter e malha 3D, reduzindo pop-in ao dirigir em velocidade.
  - **Fluidez no Mapa e Menu de Pausa (`pace`):** o jogo passa a respeitar o limite de FPS escolhido pelo jogador tambem no mapa e na pausa (acima de 30 FPS ou ilimitado).
  - **Guarda de cache de shaders NVIDIA:** protege contra perda/truncamento do `D3DSCache` do Windows preservando o cache proprio do driver.
- **Base Consolidada (Darner `v2026.12.27.01`+ / Clancy `v3.1.1` / Tequila `v0.8.2` / Homestead `v0.5.3` / Meritline `v1.8.2`):**
  - Mantidos todos os recursos anteriores: Menu AndCity em Tela Cheia, Modo VRAM, DLSS 5 (`dlss5-compat`), MFG-Unlocker `1.8.2.67`, SDL `3.4.22`, Tela Inicial com Perfis/Avatar/Importacao de Saves e pacotes Ultimate/Vintage ativos por padrao.
- **Aviso de GPU:**
  - Este projeto tem foco exclusivo em **PLACAS DE VIDEO NVIDIA**; correcoes especificas para GPUs AMD nao sao garantidas nem aplicadas como prioridade.
"@
}

$cred = ("protocol=https`nhost=github.com`nusername=andsouzam`n" | git credential fill)
$token = (($cred | Where-Object { $_ -like 'password=*' }) | Select-Object -First 1).Substring('password='.Length).Trim()
if (-not $token) { throw "Token GitHub de andsouzam nao encontrado no GCM" }

$headers = @{
    Authorization = "Bearer $token"
    Accept = "application/vnd.github+json"
    "User-Agent" = "gtavi-release-publisher"
}

function Sync-RepoFile([string]$LocalRelPath, [string]$RemotePath = $LocalRelPath) {
    $localPath = Join-Path $pkgDir $LocalRelPath
    if (-not (Test-Path $localPath)) { return }
    $bytes = [System.IO.File]::ReadAllBytes($localPath)
    $b64 = [Convert]::ToBase64String($bytes)
    $apiUri = "https://api.github.com/repos/$Repo/contents/$RemotePath"
    $sha = $null
    try {
        $cur = Invoke-RestMethod -Uri "${apiUri}?ref=main" -Headers $headers -Method Get
        $sha = $cur.sha
        $remoteBytes = [Convert]::FromBase64String(($cur.content -replace '\s', ''))
        if ([System.Linq.Enumerable]::SequenceEqual($bytes, $remoteBytes)) {
            Write-Host "Repo file $RemotePath ja esta atualizado em main."
            return
        }
    } catch {
        if ($_.Exception.Response.StatusCode.value__ -ne 404) { throw }
    }
    $payload = @{
        message = "Update $RemotePath for $ReleaseTag"
        content = $b64
        branch  = "main"
    }
    if ($sha) { $payload.sha = $sha }
    $json = $payload | ConvertTo-Json
    Invoke-RestMethod -Uri $apiUri -Headers $headers -Method Put -Body ([Text.Encoding]::UTF8.GetBytes($json)) -ContentType "application/json; charset=utf-8" | Out-Null
    Write-Host "Atualizado $RemotePath em $Repo (main)."
}

Sync-RepoFile "README.md"
Sync-RepoFile "CREDITS.md"
$docsImgDir = Join-Path $pkgDir "docs\images"
if (Test-Path $docsImgDir) {
    Get-ChildItem $docsImgDir -Filter "*.png" | Sort-Object Name | ForEach-Object {
        Sync-RepoFile ("docs\images\" + $_.Name) ("docs/images/" + $_.Name)
    }
}

$release = $null
try {
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/tags/$ReleaseTag" -Headers $headers -Method Get
    Write-Host "Release $ReleaseTag ja existe (id=$($release.id)); atualizando assets..."
} catch {
    if ($_.Exception.Response.StatusCode.value__ -ne 404) { throw }
}

if (-not $release) {
    $body = @{
        tag_name = $ReleaseTag
        target_commitish = "main"
        name = $Title
        body = $Notes
        draft = $false
        prerelease = $false
    } | ConvertTo-Json
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases" -Headers $headers -Method Post -Body ([Text.Encoding]::UTF8.GetBytes($body)) -ContentType "application/json; charset=utf-8"
    Write-Host "Criada release $($release.html_url)"
}

$uploadBase = $release.upload_url -replace '\{\?name,label\}$', ''
$existingAssets = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/$($release.id)/assets" -Headers $headers -Method Get

function Upload-Asset([string]$FilePath, [string]$ContentType) {
    $name = [System.IO.Path]::GetFileName($FilePath)
    $dup = $existingAssets | Where-Object { $_.name -eq $name }
    if ($dup) {
        Invoke-RestMethod -Uri $dup.url -Headers $headers -Method Delete | Out-Null
    }
    $sizeMb = [math]::Round((Get-Item $FilePath).Length / 1MB, 2)
    Write-Host "Enviando $name ($sizeMb MB)..."
    $url = "${uploadBase}?name=$([Uri]::EscapeDataString($name))"
    $resp = & curl.exe -f -s -S -X POST `
        -H "Authorization: Bearer $token" `
        -H "Accept: application/vnd.github+json" `
        -H "Content-Type: $ContentType" `
        --data-binary "@$FilePath" `
        $url
    if ($LASTEXITCODE -ne 0) { throw "Falha ao enviar asset $name" }
    $obj = $resp | ConvertFrom-Json
    Write-Host "OK: $($obj.browser_download_url)"
}

Upload-Asset $sumsFile "text/plain"
Upload-Asset $updateZip "application/zip"
Upload-Asset $SetupExe "application/octet-stream"
Write-Host "RELEASE_PUBLISHED=$($release.html_url)"
