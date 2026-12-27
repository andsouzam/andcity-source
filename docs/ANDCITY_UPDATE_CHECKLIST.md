# AndCity Native — Checklist de Verificação de Atualizações & Release

> Última auditoria completa: **2026-12-27**  
> Repositório principal local: `C:\Users\Anderson\darner` (branch `andcity-2026.12.25`)  
> Instalação local de testes: `F:\games\AndCity` (atual versão instalada: `v2026.12.27.01` + builds locais `a06ebf8a`)

---

## 1. Status Atual dos Projetos Base & Complementos (Auditoria 2026-12-27)

### 1.1 Projetos Core (Camada de Execução, Shaders e Launcher)

| Projeto | Origem Oficial | Versão / Base no AndCity | Última Upstream | Status | Destaques / Observações |
|---|---|---|---|---|---|
| **Darner** | [`git.gtahub.st/TrustNo1/Darner`](https://git.gtahub.st/TrustNo1/Darner) | `v2026.12.25.01` (`b71ed859`) | **`v2026.12.26.01`** (`152ae6a2` / `main` `0efee44d`) | **Atualizar** | XeSS Frame Generation + `darner get-xess`, correção de queda de FPS em sessões longas, melhorias Ultrawide, 1ª pessoa via prompt nativo com FOV independente, fallback automático Streamline, `5120x2160`, *Car detail distance*, *Volumetric ray marching*, filtros de névoa/água, Steam Controller 2026, Switch Pro prompts, afinidade Ryzen 12/16 cores, `DARNER_PC_CONTROLS=external`, correções de sombras RT/RR/teleporte. |
| **Tequila** | [`github.com/recompdev/tequila`](https://github.com/recompdev/tequila) | Portes até `v0.6.0`/`v0.7.0` (`5104cec8`) | **`v0.7.2`** (`207a096c`, 2026-12-27) | **Atualizar (cherry-pick)** | Inclui correções críticas de `Ememas07` (`#67`, `#74`, `#95`, `#96`): neblina/nuvens nos shaders, compatibilidade MFG Unlocker + Streamline com janela, fallback sem Resizable BAR no driver NVIDIA (Win10/Win11), startup com RT off, 16x AF em ângulos rasos, sombras Series S, travamento de 60 FPS apenas em loading/menu e carregador de mods clássicos/VISE. |
| **Hustler (Original)** | [`git.gtahub.st/skodar/CoinTosser`](https://git.gtahub.st/skodar/CoinTosser) | Integrado em `native/` | `CoinTosserV1` (`9defafee`, 2026-12-25) | **Em dia** | Sem commits novos após a V1. |
| **AyyLMAO (sucessor skodar)** | [`git.gtahub.st/skodar/AyyLMAO`](https://git.gtahub.st/skodar/AyyLMAO) | — (referência P&D) | **`6279a725`** (2026-12-27) | **Monitorar** | Experimentos ativos do autor do Hustler (vidros de sacada, uso de memória de GPU/CPU e testes nativos). |
| **Hustler-AMD (fork ativo)** | [`git.gtahub.st/Macko/hustler-amd`](https://git.gtahub.st/Macko/hustler-amd) | — (referência AMD) | `beta-7.1` (`2705618c`, 2026-12-26) | **Monitorar** | Correções de FSR Frame Gen sem ghosting atrás do carro e detecção RDNA 3 em APUs; útil se usuários AMD relatarem problemas. |
| **larp-more-better** | [`git.gtahub.st/larp-more-better/larp-more-better`](https://git.gtahub.st/larp-more-better/larp-more-better) | Ref. local `0.8.1` | **`v0.9.0`** + `v0.9.1` hotfix (`8e9044a0`, 2026-12-26) | **Verificar saves/presets** | Confirmar se os caminhos de save da `0.9.x` mudaram para manter compatível no importador de saves (`import_external_saves_and_achievements`). |
| **VODKA** | Descontinuado | Nunca > `0.9.2` | ⛔ **BLOQUEADO** | **NÃO USAR / NÃO ATUALIZAR** | Projeto encerrado pelo dev. Qualquer versão mais nova que `0.9.2` é considerada perigosa. Manter apenas leitura do local legado de saves no importador. |

---

### 1.2 Mods, Inputs, Mapas & Recursos Integrados

| Componente | Origem Oficial | Onde Fica / Versão Atual | Última Upstream | Status | Notas |
|---|---|---|---|---|---|
| **Homestead** (`seven`) | [`git.gtahub.st/seven/homestead`](https://git.gtahub.st/seven/homestead) / [Installer](https://git.gtahub.st/seven/homestead-installer) | `F:\games\AndCity\mods\homestead.dll` + `Homestead\` (**`0.5.1`**, `a55b4532`) | **`v0.5.2`** (`1e8614ca`, 2026-12-27) / Installer `app-v1.3.1` | **Atualizar** | Novos sofás/camas/espreguiçadeiras, **5 canais de TV**, 2 TVs novas, *Professions* 2x mais rápido, carros registrados voltam para vaga certa, correção de neblina na *Salton House* e compatibilidade 0.9. |
| **TrueKeys** | [`github.com/FiveNine/truekeys`](https://github.com/FiveNine/truekeys) | Embutido em `darner/native/truekeys` + `home/truekeys.ini` (**`0.6.2`**, `4393c80`) | **`v0.6.3`** (2026-12-26) + `main` (`729c6947`) | **Atualizar** | Corrige Nitro (`B`) x Buzina (`G`), facas/arremessáveis, prompts Break In, câmera/luz no Photo Studio, celular/mapa/academia, tradução parcial `pt-BR` e `overlay_key`. |
| **Meritline (Conquistas)** | [`github.com/iamdopamine/Meritline`](https://github.com/iamdopamine/Meritline) | Portado em `darner-pc` (ref. `5659723`) | **`v1.8.2`** (2026-12-26) | **Avaliar** | Preservação aprimorada de progresso, correções de `Backspace` vazando para o jogo e navegação no Hub. |
| **Menyoo DX12 (Online)** | [`github.com/joeplenty/menyoo-dx12`](https://github.com/joeplenty/menyoo-dx12) | Integrado em `darner-coop` / `darner-mp` (**`v4.3.2`**) | **`v4.3.2`** (2026-12-18) | **Em dia** | Mesmo release já integrado. |
| **WorldSmith Trainer** | [`git.gtahub.st/WorldSmith/WorldSmithTrainerVI`](https://git.gtahub.st/WorldSmith/WorldSmithTrainerVI) | Portado no Trainer | `v2026.12.21` | **Em dia** | Sem nova release após `2026-12-21`. |
| **Vice Mapa (Leonida Map)** | [`github.com/andsouzam/vice-mapa`](https://github.com/andsouzam/vice-mapa) | `C:\Users\Anderson\vice-mapa` + `native\leonida_map.pak` (`bf85a53a`) | `bf85a53a` (2026-12-26) | **Em dia** | Pages publicado e sincronizado. |

---

### 1.3 SDKs de Vídeo, Frame Generation, Áudio & Sistema

| SDK / DLL | Origem Oficial | Instalado no AndCity | Última Upstream | Status | Notas |
|---|---|---|---|---|---|
| **MFG-Unlocker** | [`github.com/dashdogy/MFG-Unlocker`](https://github.com/dashdogy/MFG-Unlocker) | `mfg\MFGUnlocker.dll` (**`1.7.3.5`**) | **`v1.8.2`** (2026-12-27) | **Atualizar** | Custom DLSS, Dynamic DLSS, menor latência/frametime, estimativa de motion vectors, correções RTX 20/30 >2x com overlays. |
| **Intel XeSS SDK** | [`github.com/intel/xess`](https://github.com/intel/xess) | `xess\libxess.dll` (`2.0.2.68`), `libxess_fg.dll` (`1.3.1.78`), `libxell.dll` (`1.3.2.10`) | **`v3.0.2`** (`XeSS_SDK_3.0.2.zip`, 2026-07-24) | **Atualizar c/ cuidado** | Testar junto ao novo backend XeSS FG do Darner `v2026.12.26.01` (`darner get-xess`) para confirmar ABI esperada. |
| **SDL3** | [`github.com/libsdl-org/SDL`](https://github.com/libsdl-org/SDL) | `SDL3.dll` (**`3.4.20.0`**) | **`release-3.4.22`** (2026-12-01) *(preview `3.5.2`)* | **Atualizar (estável)** | Bugfix incremental da série 3.4 para controles e Steam Controller. |
| **NVIDIA DLSS / NR5** | [`github.com/NVIDIA/DLSS`](https://github.com/NVIDIA/DLSS) | `dlss\nvngx_dlss*.dll` (**`310.9.16.0`**), `dlss\nvngx_latewarp.dll` (`310.7.0.0`), `dlss5-compat\nvngx_dlssnr.dll` (`310.9.16.0`) | **`v310.9.16`** | **Em dia** | Mesmo pacote DVS Production oficial mais recente (`compat` SHA-256 `CDFA6C1E...`). |
| **NVIDIA Streamline SDK** | [`github.com/NVIDIA-RTX/Streamline`](https://github.com/NVIDIA-RTX/Streamline) | `streamline\*.dll` (**`2.14.16.0`**) | **`v2.14.16`** | **Em dia** | Mesma versão verificada pelo Darner (`apps/darner/src/sdk_offer/portable_fetch.rs`). |
| **DLSS-G SM86 INT8** (RTX 20/30) | [`github.com/sdli1995/dlssg_for_sm86`](https://github.com/sdli1995/dlssg_for_sm86) | `dlss-int8\dlssg_sm86.dll` (`881.952` B, `898190FE...`, 2026-12-09) | **`0.4.3-bugfix2`** (2026-12-06) | **Em dia** | Nenhuma release nova após `0.4.3-bugfix2`. |
| **AMD FidelityFX SDK** | [`github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK`](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK) | `fsr\*.dll` (`v2.4.0`: FG `4.0.2.4555`, Upscaler `4.1.2.4555`, Loader `2.3.0.4555`) | **`v2.4.0`** | **Em dia** | Mesmo release oficial mais recente. |
| **D3D12 Agility SDK** | [`NuGet Microsoft.Direct3D.D3D12`](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12) | `D3D12\D3D12Core.dll` (**`1.620.2`**) | `1.621.0` (estável) / `1.722.1-preview` | **Manter `1.620.2`** | O `agility.rs` do Darner pede exatamente `1.620.2`; só atualizar quando o Darner atualizar a constante de versão SDK. |

---

## 2. Regras Inegociáveis de Segurança, Privacidade & Identidade

- [ ] **Zero VODKA > `0.9.2`**: Nunca baixar, referenciar ou empacotar código/binários de versões do VODKA posteriores a `0.9.2`.
- [ ] **Zero Vazamento Pessoal**: Conferir que nem `GTAVI-ClickAndPlay-Setup.exe` nem `GTAVI-Update.zip` contenham:
  - `home/data/` (perfis, senhas, avatares, saves, `settings.ini`, `menu_style.ini`, `achievements.json`)
  - `home/data/*/online/` (`menyooConfig.ini`, lobby/nome/UID)
  - `game-path.txt`, `Homestead/homestead-layout.*`, `homestead-ledger.tsv`, `homestead-settings.tsv`, `homestead.log`
  - `home/truekeys.ini` deve vir **exclusivamente** de `C:\Users\Anderson\darner\native\truekeys\config\truekeys.ini`.
- [ ] **Padrão Limpo de Fábrica no Setup**:
  - `settings.ini` padrão apenas com `[picture]` (`display_mode = borderless`, `sync_interval = 1`, `weather = rain`) para o primeiro boot autodetectar GPU/monitor.
  - `menu_style.ini` padrão apenas com `dlss_preset = auto`, `engine = native`, `language = pt-BR`, `rebar = 1`.
  - Nenhum perfil pré-criado (para disparar o onboarding de Nome + Avatar no primeiro acesso).
- [ ] **Preservação em Updates & Reinstalações**:
  - Validar `is_user_state_entry` (`ac_pkg/src/lib.rs`) e `should_skip_update_entry` (`ac_pkg/src/updater.rs`).
- [ ] **Marca AndCity & Ícones**:
  - Conferir que textos visíveis não exibam `"Darner"` cru (exceto créditos em `README`/release notes).
  - Conferir ícones DIB+PNG canônicos em `darner.ico` e `gtavi.ico`, recurso embutido em `darner-native.exe`, e atualização do cache de ícones do shell (`SHChangeNotify` + limpeza de `iconcache_*.db` se testar localmente).
- [ ] **`darner_native.dll` embutida**: Ao recompilar `native` (`darner_native.dll` / `darner-native.exe`), **sempre** recompilar `darner.exe` com `DARNER_NATIVE_DIR` apontando para a pasta recém-compilada, senão o `darner.exe` restaura a DLL antiga na inicialização (`apps/darner/build.rs::bundle_native`).

---

## 3. Roteiro Rápido de Verificação de Updates (PowerShell)

Execute este bloco em PowerShell 5.1 para checar todas as fontes de uma vez:

```powershell
$hdr = @{ 'User-Agent' = 'AndCityUpdateChecker' }

Write-Host "=== Forgejo (git.gtahub.st) ==="
foreach ($repo in @(
  'TrustNo1/Darner',
  'seven/homestead',
  'seven/homestead-installer',
  'skodar/CoinTosser',
  'skodar/AyyLMAO',
  'Macko/hustler-amd',
  'larp-more-better/larp-more-better',
  'WorldSmith/WorldSmithTrainerVI'
)) {
  $rels = try { Invoke-RestMethod "https://git.gtahub.st/api/v1/repos/$repo/releases?limit=1" -Headers $hdr } catch { @() }
  $coms = try { Invoke-RestMethod "https://git.gtahub.st/api/v1/repos/$repo/commits?limit=1" -Headers $hdr } catch { @() }
  $r0 = if ($rels.Count -gt 0) { "$($rels[0].tag_name) ($($rels[0].published_at))" } else { "sem release" }
  $c0 = if ($coms.Count -gt 0) { "$($coms[0].sha.Substring(0,8)) $($coms[0].commit.committer.date)" } else { "" }
  "{0,-36} rel={1,-34} head={2}" -f $repo, $r0, $c0
}

Write-Host "`n=== GitHub ==="
foreach ($repo in @(
  'recompdev/tequila',
  'FiveNine/truekeys',
  'dashdogy/MFG-Unlocker',
  'iamdopamine/Meritline',
  'joeplenty/menyoo-dx12',
  'NVIDIA/DLSS',
  'NVIDIA-RTX/Streamline',
  'sdli1995/dlssg_for_sm86',
  'GPUOpen-LibrariesAndSDKs/FidelityFX-SDK',
  'intel/xess',
  'libsdl-org/SDL'
)) {
  $rel = try { Invoke-RestMethod "https://api.github.com/repos/$repo/releases/latest" -Headers $hdr } catch { $null }
  $tag = if ($rel) { "$($rel.tag_name) ($($rel.published_at))" } else { "sem release" }
  "{0,-42} latest={1}" -f $repo, $tag
}
```

---

## 4. Checklist de Integração, Testes, Empacotamento e Release

### Fase A — Código-Fonte & Portes
- [ ] Rodar o script da Seção 3 e listar tudo que mudou desde a última tag (`gtavi-releases`).
- [ ] Fazer `git fetch origin` em `C:\Users\Anderson\darner` e revisar commits novos do Darner (`git log HEAD..origin/main --oneline`), avaliando impactos no Menu Fullscreen, Início, Tradução `pt-BR`, Teleporte/Mapa, Conquistas e Importador de Saves.
- [ ] Revisar commits novos de `recompdev/tequila` e `skodar/AyyLMAO` procurando correções nativas aplicáveis.
- [ ] Se atualizar `TrueKeys` (`native/truekeys`), reaplicar customizações marcadas `"Darner"` (`crates/host/src/darner.rs`, `hooks.rs`, `device.rs`, `lib.rs`) e confirmar suporte a `truekeys.ini`.
- [ ] Se atualizar `Homestead` (`mods/homestead.dll` + `mods/Homestead/`), limpar quaisquer arquivos de estado do jogador (`homestead-layout.*`, `homestead-ledger.tsv`, `homestead-settings.tsv`, `homestead-profile.*`, `homestead.log`, `locks`) antes de empacotar.
- [ ] Se atualizar DLLs de SDK (`MFGUnlocker.dll`, `xess/`, `SDL3.dll`), verificar assinatura/integridade e compatibilidade com `darner_native.dll` (atenção especial a `dlss5-compat/nvngx_dlssnr.dll`, cujo SHA-256 é fixado em `neural.rs`).

### Fase B — Compilação & Testes Automatizados
- [ ] Rodar testes dos crates nativos alterados:
  - `Set-Location C:\Users\Anderson\darner\native; cargo test --offline -p darner-game`
  - `cargo test --offline -p darner-pc panels::f1::look::` e filtros dos módulos alterados (`settings::tests`, `render::neural::tests`, `achievements::`, `player::`, `map::`).
- [ ] Rodar testes do empacotador/instalador:
  - `Set-Location <scratch>\ac_pkg; cargo test --offline` (sem warnings).
- [ ] Compilar binários **portáteis `x86-64-v3`** para distribuição (`GTAVI-ClickAndPlay-Setup.exe` + `GTAVI-Update.zip`) e binários **locais `-C target-cpu=native`** (`znver3`) para `F:\games\AndCity`.
- [ ] Lembrar de embutir `DARNER_NATIVE_DIR` e `DARNER_ICON` ao compilar `darner.exe`.

### Fase C — Auditoria do Setup / Update & Teste Local
- [ ] Gerar pacote com `rebuild_installer.ps1 -ReleaseTag "vYYYY.MM.DD.XX"`.
- [ ] Confirmar que a auditoria automática contra vazamento passou (`Setup ZIP audit CLEAN`).
- [ ] Auditar manualmente por Python o ZIP embutido em `GTAVI-ClickAndPlay-Setup.exe` e `GTAVI-Update.zip` (`home/` só pode ter `home/truekeys.ini` no Setup e nada em `home/` no Update).
- [ ] Rodar smoke test `--silent` do `GTAVI-ClickAndPlay-Setup.exe` em pasta temporária confirmando:
  - gravação limpa de `settings.ini` e `menu_style.ini`,
  - `game-path.txt` escrito corretamente com `--game`,
  - preservação de save pré-existente na pasta temporária,
  - remoção da pasta temporária após validar.
- [ ] Testar no jogo (`F:\games\AndCity`) com seus saves/configs preservados:
  - Menu Inicial (`Continuar` / criação e edição de perfil / confirmação ao sair),
  - Configurações em Tela Cheia (abas `Tela`, `Gráficos`, sliders e presets PS5/Xbox),
  - Mapa Leonida (teleporte duplo clique + zoom/analógico), Conquistas, Homestead (`v0.5.x`), DLSSNR5 (`15%..100%`) e Frame Generation.

### Fase D — Publicação no GitHub (`andsouzam/gtavi-releases`)
- [ ] Conferir créditos atualizados nas notas da release (`Darner`, `Hustler`, `Tequila`, `Homestead`, `TrueKeys`, `Meritline`, `Menyoo DX12`, `MFG-Unlocker`, `dlssg_for_sm86`, `Vice Mapa`).
- [ ] Publicar release com `publish_release.ps1 -ReleaseTag "vYYYY.MM.DD.XX"`.
- [ ] Validar via `https://api.github.com/repos/andsouzam/gtavi-releases/releases/latest` que `tag_name`, `draft=False` e os 3 assets (`GTAVI-ClickAndPlay-Setup.exe`, `GTAVI-Update.zip`, `SHA256SUMS.txt`) estão íntegros.
- [ ] Atualizar o cabeçalho de versão/data no topo deste checklist e commitar no repositório.
