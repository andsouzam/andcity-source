param(
    [Parameter(Mandatory=$true)][string]$ReleaseTag,
    [string]$Title = "",
    [string]$Notes = "",
    [string]$Repo = "andsouzam/gtavi-releases",
    [string]$SetupExe = (Join-Path $PSScriptRoot "out\GTAVI-ClickAndPlay-Setup.exe"),
    [switch]$AllowOverwrite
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
    $Notes = @'
Atualizacao __TAG__ do GTAVI (AndCity):
- **Menu de Pausa & Mapa de Leonida:**
  - **Menu de Pausa reorganizado:** nova ordem (`Mapa -> Mapa de Leonida -> Jogo -> Estudio de fotos -> Homestead -> Conquistas -> Configuracoes -> Menu AndCity -> Ajuda`), com acesso restaurado ao `Mapa` nativo e remocao do item inativo `Loja`.
  - **Mapa de Leonida refinado:** eliminada a oscilacao/cintilacao das bolhas de agrupamento (`clustering` deterministico), aumentado o espacamento de aglutinacao no zoom distante e exibicao integral dos pontos ao aproximar o zoom.
- **Multi-Frame Generation & Controles (`MFG` / `TrueKeys`):**
  - **MFG em RTX 40 (`mfg.rs`):** rastreamento por par `(modulo, caminho)` para desbloquear tanto `nvngx_dlssg.dll` pre-carregada quanto provedores OTA `.bin` carregados posteriormente.
  - **Dicas na tela (`toast.rs`):** traducao da dica do `ALT` para o idioma ativo (incluindo `pt-BR`), exibicao restrita ao gameplay em teclado/mouse e remocao do aviso inicial de `H` do Homestead.
- **Portes Seletivos do Clancy `v3.1.2` + `v3.1.3` (foco NVIDIA, 8 GB VRAM e sem ReBAR):**
  - **Paralelismo de jobs (`job_share`):** jobs de worker passam a acordar trabalhadores em paralelo (`DARNER_NATIVE_JOB_SHARE=0` desativa).
  - **Arenas em VRAM sem Resizable BAR (`mirror` / `filled`):** sistemas sem ReBAR passam a espelhar dados de frames e paginas gravadas diretamente para VRAM da placa com inicializacao zerada segura.
  - **RTX 50 (drivers 616..620) & DLSS:** sombras solares tiled em `-Od` para evitar falta de memoria no compilador de driver nessas versoes; mascara de particulas/vidros enviada ao DLSS (`DLSS.Input.Bias.Current.Color.Mask`), atalhos rapidos de formato DXGI/pool, UAV nulo tipado e guarda `DARNER_SKIP_SHADERS`.
  - **8 GB VRAM & Estabilidade WDDM:** reducao gradual do cache RAM->VRAM (`eased`), pacing na devolucao de heaps/snapshots (`GIVE_EVERY` / `BETWEEN`), histerese `NOT_SHORT`, encolhimento de buffers temporarios RT e recuperacao de residencia (`Evict`/`MakeResident`, `DARNER_CARD_RECLAIM=0` desativa).
  - **Qualidade de vida & Seguranca:** bloqueio temporario de atalhos de Teclas de Aderencia/Alternancia/Filtro enquanto o jogo esta em primeiro plano (`DARNER_STICKY_KEYS=0` desativa), acesso de leitura em secoes `PAGE_NOACCESS` para loaders de mods, limite automatico de threads apos falhas consecutivas na compilacao de shaders, e novos caps de **25 FPS** e **50 FPS**.
- **Atualizador & Instalador:**
  - Suporte a manifesto de limpeza de arquivos/subpastas obsoletos (`.andcity-remove.txt`) durante atualizacoes e reinstalacoes, preservando integralmente saves, perfis, configs e dados do Homestead, alem de retry contra travas temporarias de antivirus no `pack_installer`.
- **Base Consolidada (Darner `v2026.12.27.01`+ / Clancy `v3.1.3` / Tequila `v0.8.2` / Homestead `v0.5.3` / Meritline `v1.8.2`):**
  - Mantidos todos os recursos anteriores: Menu AndCity em Tela Cheia, Modo VRAM, DLSS 5 (`dlss5-compat`), MFG-Unlocker `1.8.2.67`, SDL `3.4.22`, Tela Inicial com Perfis/Avatar/Importacao de Saves e pacotes Ultimate/Vintage ativos por padrao.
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
