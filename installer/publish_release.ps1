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
- **Modo VRAM (Graficos) & Ajustes de Interface:**
  - Adicionada a opcao **Modo VRAM** (`Ligado` / `Desligado`) em **Graficos** (encerrando `explorer.exe` e shell UI do Windows durante o jogo para liberar VRAM extra em GPUs de 8 GB, com restauracao automatica ao desligar, sair, reiniciar ou encerrar).
  - Adicionados badges circulares ao redor das teclas **`A`** e **`B`** no modal de confirmacao de reinicio (`REINICIAR AGORA` / `MAIS TARDE`) e adicionadas capturas reais das telas iniciais e opcoes ao `README.md`.
- **Intel XeSS Frame Generation + Base Atualizada:**
  - Suporte a **Intel XeSS Frame Generation**, melhorias de **Ultrawide** (`21:9` / `32:9`), 1a pessoa nativa com FOV independente a pe e em veiculos, melhorias de Ray Tracing / Ray Reconstruction (Beer RR) e estabilidade no carregamento/teleporte.
- **Telas Nativas, Perfis & Mapa:**
  - **Tela Inicial Nativa** com criacao guiada de perfil, escolha de avatar de personagens de GTA VI (ou foto propria), senha individual e protecao contra exclusao.
  - **Menu AndCity (Tela Cheia)** em **Pausa > Menu AndCity** e **Tela Inicial > Opcoes** com presets unificados **Xbox Series S / Series X / PS5 / PS5 Pro** (mantendo resolucao e proporcao livres), DLSS 5 Neural Rendering com **estilo, passagens (1-10) e escala (15%-100%)**, opcoes de **HDR exibidas conforme disponibilidade**, **confirmacao de reinicio recarregando o ultimo save automaticamente**, **importacao de save sem reiniciar pela Tela Inicial**, **complementos Ultimate/Pacote Vintage ativos por padrao** e preparacao de shaders com contagem correta de etapas.
  - **Atlas Interativo de Leonida** em Tela Cheia com mais de 11.000 pontos, modo Dia/Noite, GPS ao vivo, teleporte por duplo clique ou controle completo.
- **Otimizacoes de Engine & Controles (Tequila v0.7.2 & TrueKeys v0.6.3):**
  - Melhor compatibilidade Streamline/MFG, pacing de texturas/shaders, limite de FPS em telas de carregamento, deteccao aprimorada de controle PlayStation, escala proporcional do medidor em Ultrawide e ajustes finos em combates/minigames.
- **Addons & Runtimes Atualizados:**
  - **Homestead `v0.5.2`**, **MFG-Unlocker `v1.8.2`** (tambem no pacote incremental) e **SDL3 `3.4.22.0`**, alem de pacote DLSS completo embutido e **Importar save** disponivel no Instalador, em `Menu AndCity > Saves > Importar save...` e em `F1 > Saves > Importar save...`.
- **Correcao no Instalador (`GTAVI-ClickAndPlay-Setup.exe`):**
  - Corrigido travamento ao abrir a interface do instalador e adicionada indicacao de progresso em tempo real durante a instalacao.

Consulte `README.md` e `CREDITS.md` no repositorio para todos os recursos, atalhos e creditos completos da comunidade.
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
