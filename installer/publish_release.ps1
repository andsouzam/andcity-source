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
- **Modal Unificado de Atualizacao (Tema AndCity):**
  - A deteccao de nova versao, o download com verificacao SHA-256 e progresso em tempo real, eventuais avisos/erros e a tela final de conclusao agora acontecem dentro do mesmo modal estilizado do **GTAVI (AndCity)**, sem caixas de dialogo genericas do Windows.
- **Correcoes de Fantasmas em Alta Velocidade & Renderizacao (Darner upstream):**
  - Eliminados rastros e aneis fantasmas em veiculos/rodas em alta velocidade no **Ray Tracing**, **Ray Reconstruction** e sombras no **FSR Frame Generation**.
  - Correcao do nivel de textura (**LOD / mip bias**) para upscalers (DLSS, FSR e XeSS), recuperando nitidez de vidros e entrada de luz natural nos reflexos.
  - Adicionada a opcao **`Preservar brilho das luzes` (`NR Keep Lights`)** no **DLSS 5 Neural Rendering**, nitidez preservando cores do sol e bordas coloridas mesmo com vinheta desligada (`render.pack` atualizado).
- **Novos Recursos & Correcoes (Tequila v0.8.0):**
  - **Modo RenoDX HDR:** nova opcao em **Tela > HDR (`Desligado / HDR10 / RenoDX HDR`)**, suavizando realces de brilho em direção ao pico do monitor sem estourar cores (requer HDR do Windows).
  - **Veiculos e NPCs no Ray Tracing mais distantes:** reflexos de carros e pedestres surgem bem mais cedo (~150 m) em pistas molhadas em todas as qualidades de RT.
  - **Sombras Solares e Noturnas Nitidas (opcional):** nova opcao em **Graficos > Avancados > Iluminacao** para quem quiser ativar o preset de alta definicao de sombras CSM + luzes noturnas.
  - **Audio Surround 5.1/7.1 Real:** detecta automaticamente caixas de som, HDMI/DisplayPort e multicanal sem forcar estereo de fone (`DARNER_AUDIO_HEADPHONES`).
  - **Controles, Clima e Cache:** gatilhos DualSense liberados ao dar zoom no mapa, watchdog climatico funcional mesmo apos cheats, protecao de cache para texturas ainda nao carregadas e mouse nativo livre de conflito com TrueKeys.
- **Estabilidade do Motor, Agua & Suporte VISE (Clancy v3.0.0):**
  - **5 Guardas Nativos Anti-Crash/Travamento:** protecao contra pool de elementos vazia (`0xC32580`), correcao de mascara de 64 bits em pools de jobs (`SLOT_POOLS`), validacao contra loop infinito no pool de GPU de veiculos, liberacao cooperativa de nucleos ao enfileirar tarefas (`QUEUE_PUT_YIELD`) e espera segura na fila de fases de renderizacao (`PHASE_QUEUE_WAIT`).
  - **Agua sem Cintilacao:** sincronizacao das ondas e espumas em piscinas, fontes e banheiras (`WATER_DISTURBER_ORDER`).
  - **Suporte ao Script Host VISE (`mods\vise`):** inicializacao nativa automatica para plugins e scripts Luau do VISE 1.2.0+, alem de limite inteligente do cache DirectStorage em discos menores (maximo de 20 GB ou 1/4 do espaco livre) e novas resolucoes `1600x900` / `3840x1080`.
- **Estabilidade, Desempenho & TrueKeys:**
  - Mensagens no celular com zero queda de FPS em **TrueKeys**, tecla dedicada **`U`** para porta-malas e reparo inteligente contra amassados nas opcoes de veiculo.
  - Mais espaco de objetos/descritores (`60.000` entradas), reutilizacao mais rapida de recursos e compilacao imediata de PSOs.
- **Aviso de GPU:**
  - Este projeto tem foco exclusivo em **PLACAS DE VIDEO NVIDIA**; nao oferecemos melhorias dedicadas nem garantias de funcionamento em GPUs AMD.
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
