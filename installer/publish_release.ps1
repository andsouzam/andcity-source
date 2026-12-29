param(
    [Parameter(Mandatory=$true)][string]$ReleaseTag,
    [string]$Title = "",
    [string]$Notes = "",
    [string]$Repo = "andsouzam/gtavi-releases",
    [string]$SetupExe = "",
    [switch]$AllowOverwrite
)

$ErrorActionPreference = "Stop"
$pkgDir = $PSScriptRoot
$outDir = Join-Path $pkgDir "out"
if (-not $SetupExe) { $SetupExe = Join-Path $outDir "GTAVI-ClickAndPlay-Setup.exe" }
$updateZip = Join-Path $outDir "GTAVI-Update.zip"
$sumsFile = Join-Path $outDir "SHA256SUMS.txt"

foreach ($f in @($updateZip, $sumsFile, $SetupExe)) {
    if (-not (Test-Path $f)) { throw "Asset ausente: $f" }
}

if (-not $Title) { $Title = "GTAVI (AndCity) $ReleaseTag" }
if (-not $Notes) {
    $Notes = @'
Atualizacao __TAG__ do GTAVI (AndCity):
- **Estabilidade do Modo Online Cooperativo & Teleporte (`v2026.12.29.05`):**
  - **Correcao de crash em teleporte pelo Mapa de Leonida:** sincronizacao de estado de pouso/loading (`world_suspended`), protecao de estabilizacao quando jogadores saltam >100 m ou entram na bolha de streaming (evitando alocacao simultanea de proxies no ar), escalonamento de spawn (1 ped / 1 veiculo por frame) e bombeamento completo de filas pendentes no loop principal.
  - **Seguranca de memoria (`SAFE_MEM`) & pools:** TTLs reduzidos para paginas volateis, registro dos limites da imagem PE do jogo, invalidacao imediata em teleportes/despawns/transicoes de missao e validacao em pool antes de alterar ou destruir entidades.
  - **Resiliencia de sessao, protocolo & relay:** limites corrigidos no pacote `WorldSync` (34 entidades + trailer compativel com clientes v4.3.2), failover multi-regiao ao hospedar, sobrevivencia em **Direct P2P** quando o relay reinicia/retorna `RoomNotFound`, limpeza automatica de slots fantasmas no relay em caso de queda/troca de porta e nova tentativa autenticada com `peer_id` novo em `NotInRoom`.
  - **Reconexao com 1 clique, barra superior de status & HUD:** novo botao **Reconectar ultima sessao** na aba `F1 > Online` apos quedas/crashes, notificacoes unificadas na tela para eventos/erros de rede, barra discreta de sessao no topo durante partidas ativas e novas opcoes persistentes (`Sincronizar modo historia`, `Sincronizar trafego e NPCs`, `Barra superior da sessao`) nos 12 idiomas.
- **Otimizacoes de Motor, CPU, GPU e VRAM (Portes Seletivos PengVIn + Hotfix `v2026.12.29.04`):**
  - **Caminhos Nativos AVX2/FMA & Lock-Free (`engine::native_jobs`, `DARNER_NATIVE_JOBS=0` desativa):** aceleracao SIMD de culling e visibilidade (`visibility` / `visible`), fila de simulacao/transformacoes (`simulation`), cache geracional de materiais/tabelas/extensoes, ordenacao radix e juncao de draws (`draws::order`), lookup lock-free de indices, reciclagem vetorizada de buckets e dependencia de jobs em AVX2.
  - **Escalonamento Windows (`MMCSS`), L3 & 8 GB VRAM:** prioridade `Pro Audio` para audio e workers, ajuste a topologia real de cache L3/CCD, deduplicacao de texturas residentes e correcao de inicializacao em `scene` (`v2026.12.29.04`).
- **Preservacao & Base Consolidada:**
  - **Limpeza segura no update:** protecao reforcada no instalador/atualizador para preservar saves, perfis, `homestead-lamps.tsv` e `homestead-parked.tsv` dos jogadores e remover arquivos obsoletos com seguranca via manifesto.
  - **Base completa mantida:** Darner (`7eff0099`/`e9f69454`), Clancy `v3.1.3`, Tequila `v0.8.2`, Homestead `v0.5.3`, Meritline `v1.8.2`, Menu AndCity em Tela Cheia, Mapa de Leonida, Modo VRAM, DLSS 5 (`dlss5-compat`), MFG-Unlocker `1.8.2` (RTX 20/30/40/50), SDL `3.4.22`, Tela Inicial com Perfis/Avatar/Importacao e Edicao Ultimate + Pacote Vintage ativos por padrao.
- **Aviso de GPU:**
  - Este projeto tem foco exclusivo em **PLACAS DE VIDEO NVIDIA**; correcoes especificas para GPUs AMD nao sao garantidas nem aplicadas como prioridade.
'@.Replace('__TAG__', $ReleaseTag)
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zVerify = [System.IO.Compression.ZipFile]::OpenRead($updateZip)
try {
    $verEntry = $zVerify.Entries | Where-Object { $_.FullName -ieq "version.txt" } | Select-Object -First 1
    if (-not $verEntry) { throw "ABORTED: GTAVI-Update.zip nao contem version.txt." }
    $reader = [System.IO.StreamReader]::new($verEntry.Open(), [System.Text.Encoding]::UTF8)
    try {
        $zipVer = $reader.ReadToEnd().Trim()
    } finally {
        $reader.Dispose()
    }
    if ($zipVer -ne $ReleaseTag) {
        throw "ABORTED: GTAVI-Update.zip esta empacotado com version.txt='$zipVer', diferente de '$ReleaseTag'. Execute rebuild_installer.ps1 -ReleaseTag '$ReleaseTag' primeiro."
    }
} finally {
    $zVerify.Dispose()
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

$release = $null
try {
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/tags/$ReleaseTag" -Headers $headers -Method Get
} catch {
    if ($_.Exception.Response -and $_.Exception.Response.StatusCode.value__ -eq 404) {
        $release = $null
    } else {
        throw
    }
}

if ($release) {
    if (-not $AllowOverwrite) {
        throw "ABORTED: a release '$ReleaseTag' ja existe no GitHub ($($release.html_url), id=$($release.id)). Publique uma nova tag (ex: incrementando o sufixo .NN) ou passe -AllowOverwrite explicitamente."
    }
    Write-Host "Release $ReleaseTag ja existe (id=$($release.id)); atualizando assets (-AllowOverwrite)..."
}

Sync-RepoFile "README.md"
Sync-RepoFile "CREDITS.md"
$docsImgDir = Join-Path $pkgDir "docs\images"
if (Test-Path $docsImgDir) {
    Get-ChildItem $docsImgDir -Filter "*.png" | Sort-Object Name | ForEach-Object {
        Sync-RepoFile ("docs\images\" + $_.Name) ("docs/images/" + $_.Name)
    }
}

if ($release) {
    $patchBody = @{
        name = $Title
        body = $Notes
    } | ConvertTo-Json
    $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/$($release.id)" -Headers $headers -Method Patch -Body ([Text.Encoding]::UTF8.GetBytes($patchBody)) -ContentType "application/json; charset=utf-8"
} else {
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
