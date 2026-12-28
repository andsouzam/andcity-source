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
- **Organizacao dos Menus (`Tela`, `Graficos`, `Avancados` & `Trainer`):**
  - **Graficos:** recursos do **DLSS 5 Neural Rendering** agrupados em sua propria secao (**DLSS 5**), mantendo `Console / Qualidade`, `Modo VRAM`, `Upscaler`, `Geracao de quadros`, `Ray Tracing` e `Efeitos de tela` bem separados.
  - **Tela:** opcoes divididas em **Saida**, **Latencia**, **HDR** (visivel quando suportado) e **Imagem**.
  - **Graficos >> Avancados:** expandido em grupos organizados para **Distancia de objetos e LOD**, **Geometria, tesselacao e renderizacao**, **Agua** (simulacao, ondas, tesselacao, iluminacao e reflexos), alem de **Sombras RT**, **Iluminacao** e **Texturas**.
  - **Trainer Oculto por Padrao:** a aba **Trainer** agora inicia oculta (`trainer.ini` protegido em atualizacoes) e pode ser ligada/desligada a qualquer momento pela chave **`Mostrar aba Trainer`** em **Menu AndCity > Jogo**.
- **Importacao de Saves `Clancy` e `Tequila` + Criacao de Perfil:**
  - Deteccao e importacao automatica de saves e conquistas de **Clancy (`clancy-larp`)** e **Tequila (`recompdev/tequila`)** alem de VODKA, `larp-more-better` e backups ZIP — tanto pelo instalador **`GTAVI-ClickAndPlay-Setup.exe`** quanto dentro do jogo em **Menu AndCity > Saves**.
  - Adicionada a opcao **`Importar save`** diretamente na tela **Criar seu perfil**, permitindo importar de fontes detectadas ou escolher qualquer pasta no PC logo ao criar o perfil.
- **Correcoes de Engine & Frame Generation (`clancy-larp` / `mandy` / `coroq` / `tequila`):**
  - Protecoes contra falhas de esqueletos (`DARNER_BROKEN_HALVES`), sentinelas de busca em tabelas (`DARNER_LIST_SEARCH`) e acessos vazios (`DARNER_END_STOP`), limpeza do pool de quadros (`frame_pools.rs`), correcao de sombra RT no primeiro movimento e transparencia da camera submersa (`DARNER_FIRST_MOVE`, `DARNER_WATER_GLASS`), estabilizacao de frustum em `f64` (`DARNER_STEADY_NEAR_DETAIL`) e reset automatico de historico optico em cortes de camera/pausas para Frame Generation (`DARNER_FG_HISTORY_BREAKS`).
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
