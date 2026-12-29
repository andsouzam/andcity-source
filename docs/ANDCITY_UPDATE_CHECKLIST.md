# AndCity Native — Checklist de Verificação de Atualizações & Release

> Última auditoria completa: **2026-12-29**  
> Repositório principal local: `C:\Users\Anderson\darner` (branch `andcity-2026.12.25`)  
> Instalação local de testes: `F:\games\AndCity` (versão preparada: `v2026.12.28.02`) + testes em `F:\games\AndCityteste` (`2026-12-29`)

---

## 1. Status Atual dos Projetos Base & Complementos (Auditoria 2026-12-29)

### 1.1 Projetos Core (Camada de Execução, Shaders e Launcher)

| Projeto | Origem Oficial | Versão / Base no AndCity | Última Upstream | Status | Destaques / Observações |
|---|---|---|---|---|---|
| **Darner** | [`git.gtahub.st/TrustNo1/Darner`](https://git.gtahub.st/TrustNo1/Darner) | `v2026.12.27.01` (`7eff0099`) + portes seletivos até `e9f69454` | **`v2026.12.27.01`** (`7eff0099`) | **Em dia (porte seletivo NVIDIA/AndCity)** | Portados: cache RAM→VRAM 25% + reenvio (`6745d47f`/`dadeba34`), heap shader NVIDIA (`7eff0099`), sampler MIP do upscaler (`578f8db6`), seletores de **Monitor**, **Proporção 3:2**, **Tecla F7**, **ocultar aviso de shaders**, **luz DLSS 5 (`7eedb024`)**, `still.rs`, Switch Pro, `GasRiseMs`, `NoMouse`, `SlowedOnMap`, **DualSense Speed Limiter (`cabdef78`)** e traduções (omitido `Quit game` na pausa e overrides de marca). |
| **Tequila** | [`github.com/recompdev/tequila`](https://github.com/recompdev/tequila) | Portes seletivos até **`v0.8.2`** (`dc9231d5`) | **`v0.8.2`** (2026-12-29) | **Atualizado p/ `v0.8.2` (porte seletivo NVIDIA/geral)** | Em `v0.8.2`: portados **`tree_fade` (transição de árvores 5 m→10 m, `ab869c2b`)**, **`pace` no mapa/menu pausa (`2a47aeae`)** e **guarda de cache de shaders quando `D3DSCache` truncar (`ea419880`)**; `cutscene_can_be_asked` (`70dd8b15`), `full_reflections` (`61772cc2`), filtro de folhas no GI (`34fb51b8`) e fluxo direto NVIDIA DLSS 5 já presentes. Omitidos fixes AMD/RDNA2, XeSS/XeFG barriers (`ef01cace`), PT uint stride (tequila-only `PtSlots`) e launcher UI própria do Tequila. |
| **clancy-larp** | [`github.com/ka1qux/clancy-larp`](https://github.com/ka1qux/clancy-larp) | Portes seletivos até **`v3.1.3`** | **`v3.1.3`** (2026-12-29) | **Atualizado p/ `v3.1.3` (porte seletivo NVIDIA/geral)** | Em `v3.1.2` + `v3.1.3`: portados **`job_share`**, arenas em VRAM sem ReBAR (`mirror`/`filled`), **RTX 50 (`616..620`) `-Od`** (`191ecaed66eea3b1.plain.dxil`), **máscara DLSS**, **`decode::FAMILY`**, **`pool::take`** por palavra, **`DARNER_SKIP_SHADERS`**, **`DARNER_STICKY_KEYS`**, **`program::can_be_read`**, **`DARNER_CARD_RECLAIM`**, pacing de heaps/snapshots em 8 GB (`eased`, `GIVE_EVERY`, `BETWEEN`), **`NOT_SHORT`**, **`Bench`** shrink (20 s), **`views`** typed null UAV + zero-init em `copy`, FPS **25/50** e limite de threads pós-falha (`compiling.txt`). Omitidos `series_s_pool`, remoção do toggle RT, `Rest` PSO, AMD/Intel `held_back`/UMA e `truekeys.asi`. |
| **Hustler (Original)** | [`git.gtahub.st/skodar/CoinTosser`](https://git.gtahub.st/skodar/CoinTosser) | Integrado em `native/` | `CoinTosserV1` (`9defafee`, 2026-12-25) | **Em dia** | Sem commits novos após a V1. |
| **AyyLMAO (sucessor skodar)** | [`git.gtahub.st/skodar/AyyLMAO`](https://git.gtahub.st/skodar/AyyLMAO) | Ref. avaliada (`68a4d090`) | `68a4d090` (2026-12-27) | **Monitorar** | Foco em otimizações específicas de código AMD RDNA 3 / XeSS; manter monitoramento para fixes NVIDIA/gerais. |
| **Hustler-AMD (fork ativo)** | [`git.gtahub.st/Macko/hustler-amd`](https://git.gtahub.st/Macko/hustler-amd) | — (referência AMD) | `beta-7.1` (`2705618c`, 2026-12-26) | **Monitorar (AMD)** | Mantido apenas como referência para usuários AMD (projeto com foco NVIDIA). |
| **larp-more-better** | [`git.gtahub.st/larp-more-better/larp-more-better`](https://git.gtahub.st/larp-more-better/larp-more-better) | Ref. local `0.8.1` | **`v0.9.0`** + `v0.9.1` hotfix (`8e9044a0`, 2026-12-26) | **Em dia (saves/presets)** | Caminhos de save verificados no importador; presets PS5 / Xbox / Beer RR preservados. |
| **PengVIn** | [`rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b`](https://radicle.network/nodes/oak.radicle.garden/rad:z2K8fticzSEZb5PF9YDFk2GHY3V3b) | Portes seletivos Windows + NVIDIA (`v2026.12.29.03`) | Mainline (`GPL-3.0`) | **Atualizado (`v2026.12.29.03`)** | Portados: `near`/`replace` W^X em `darner-loader`, MMCSS + topologia L3 (`system`/`darner-sound`), `tupdate`/`fence_polls`/`spin_fixes`/`render::{objects,submit}`, 6 guardas (`script_shutdown_gc`, `ccd_pair_lookup`, `secmo_colliders`, `task_delete_sync`, `world_clear_sync`, `leg_ik_bound`), `mixer`, `map_types`, `entity_rates` (13 submódulos), `prefetch_l2`, dedup/pipeline caps 8 GB VRAM (`files`/`files_card`/`pipelines`), e `engine::native_jobs` Grupos A+B AVX2/FMA (`visibility`, `visible/*`, `simulation/*`, `prepare/*`, `batches`, `coronas`, `instance_indices`, `light_volumes`, `texture_table`, `waiters`, `ready_calls`, `body/*`, `decide/*`, `draws/{exact,order}`, `alone/*`, `chores/*`, `scene/*`, `single/*`, `sweeps::purge`). Omitidos itens Linux/futex/HLE/AMD/PS5-shader. |
| **VODKA** | Descontinuado | Nunca > `0.9.2` | ⛔ **BLOQUEADO** | **NÃO USAR / NÃO ATUALIZAR** | Projeto encerrado pelo dev. Qualquer versão mais nova que `0.9.2` é considerada perigosa. Manter apenas leitura do local legado de saves no importador. |

---

### 1.2 Mods, Inputs, Mapas & Recursos Integrados

| Componente | Origem Oficial | Onde Fica / Versão Atual | Última Upstream | Status | Notas |
|---|---|---|---|---|---|
| **Homestead** (`seven`) | [`git.gtahub.st/seven/homestead`](https://git.gtahub.st/seven/homestead) / [Installer](https://git.gtahub.st/seven/homestead-installer) | `mods/homestead.dll` + `Homestead\` (**`v0.5.3`**, empacotado no Setup/Update) | **`v0.5.3`** (2026-12-28) | **Atualizado p/ `v0.5.3`** | Pacote limpo em staging (`MANIFEST`: `Homestead 0.5.3`) sem arquivos de save/perfil (`homestead-*.tsv`, `profile.txt`, `.lock`, `.log`). |
| **TrueKeys** | [`github.com/FiveNine/truekeys`](https://github.com/FiveNine/truekeys) | `darner/native/truekeys` (porte seletivo **`v0.6.3+` / `main`**) | `main` (`e442c01f`+, 2026-12-28) | **Em dia (porte seletivo)** | Portados: **aceleração gradual no teclado (`Gas` / `GasRiseMs`)**, ações arcade `MINIGAME_*`, `click_confirms`, `vehicle` `G`, `melee` curto `R`, prioridade de ícones `own`/`key`, mantendo Nitro (`B`) x Buzina (`G`) e `host::darner`. |
| **Meritline (Conquistas)** | [`github.com/iamdopamine/Meritline`](https://github.com/iamdopamine/Meritline) | Portado em `darner-pc` (**`v1.8.2`**) | **`v1.8.2`** (2026-12-26) | **Em dia (`v1.8.2`)** | Portados: controle de som de navegação, guarda `Alt+Enter`/`Alt+Tab`, guarda `DrawTextW` vazio, catálogo oficial de conquistas (`EN`), 12 idiomas via `language_tag` e preservação de progresso. |
| **Menyoo DX12 (Online)** | [`github.com/joeplenty/menyoo-dx12`](https://github.com/joeplenty/menyoo-dx12) | Integrado em `darner-coop` / `darner-mp` (**`v4.3.2`**) | **`v4.3.2`** (2026-12-18) | **Em dia** | Mesmo release já integrado. |
| **WorldSmith Trainer** | [`git.gtahub.st/WorldSmith/WorldSmithTrainerVI`](https://git.gtahub.st/WorldSmith/WorldSmithTrainerVI) | Portado no Trainer | `v2026.12.21` | **Em dia** | Sem nova release após `2026-12-21`. |
| **Vice Mapa (Leonida Map)** | [`github.com/andsouzam/vice-mapa`](https://github.com/andsouzam/vice-mapa) | `C:\Users\Anderson\vice-mapa` + `native\leonida_map.pak` (`bf85a53a`) | `bf85a53a` (2026-12-26) | **Em dia** | Pages publicado e sincronizado. |

---

### 1.3 SDKs de Vídeo, Frame Generation, Áudio & Sistema

| SDK / DLL | Origem Oficial | Instalado no AndCity | Última Upstream | Status | Notas |
|---|---|---|---|---|---|
| **MFG-Unlocker** | [`github.com/dashdogy/MFG-Unlocker`](https://github.com/dashdogy/MFG-Unlocker) | `mfg\MFGUnlocker.dll` (**`1.8.2.67`**) | **`v1.8.2`** (2026-12-27) | **Em dia** | Atualizado para `1.8.2.67` (`F:\games\AndCity\mfg\`, Setup e Update). |
| **Intel XeSS SDK** | [`github.com/intel/xess`](https://github.com/intel/xess) | `xess\libxess.dll` (`2.0.2.68`), `libxess_fg.dll` (`1.3.1.78`), `libxell.dll` (`1.3.2.10`) | **`v3.0.2`** (`XeSS_SDK_3.0.2.zip`, 2026-07-24) | **Em dia / compatibilidade NVIDIA** | Verificar junto ao `darner get-xess` apenas se desejar testar SDK 3.x separado. |
| **SDL3** | [`github.com/libsdl-org/SDL`](https://github.com/libsdl-org/SDL) | `SDL3.dll` (**`3.4.22.0`**) | **`release-3.4.22`** (2026-12-01) *(preview `3.5.2`)* | **Em dia** | Atualizado para `3.4.22.0` (`F:\games\AndCity\SDL3.dll`, Setup e Update). |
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
- [x] Rodar o script da Seção 3 e listar tudo que mudou desde a última tag (`gtavi-releases`).
- [x] Fazer `git fetch origin` em `C:\Users\Anderson\darner` e revisar commits novos do Darner (`7eff0099` + seletivo `e9f69454`), preservando Menu Fullscreen, Início, `pt-BR`, Teleporte/Mapa, Conquistas e Importador de Saves.
- [x] Revisar commits novos de `recompdev/tequila` (`v0.8.2`), `ka1qux/clancy-larp` (`v3.1.2` + `v3.1.3`), `FiveNine/truekeys`, `iamdopamine/Meritline` (`v1.8.2`), `seven/homestead` (`v0.5.3`) e `skodar/AyyLMAO` procurando correções NVIDIA/gerais aplicáveis.
- [x] Reaplicar customizações de `TrueKeys` (`native/truekeys`) preservando Nitro (`B`) x Buzina (`G`), `host::darner` e `truekeys.ini`.
- [x] Atualizar `Homestead` (`v0.5.3`) em staging limpo sem arquivos de estado do jogador (`homestead-*.tsv`, `profile.txt`, `.lock`, `.log`).
- [x] Verificar `MFGUnlocker.dll` (`1.8.2.67`), `SDL3.dll` (`3.4.22.0`), `D3D12Core.dll` (`1.620.2`) e `dlss5-compat/nvngx_dlssnr.dll` (`CDFA6C1E...`).

### Fase B — Compilação & Testes Automatizados
- [x] Rodar testes dos crates nativos e raiz alterados (`darner-core`, `darner-game`, `darner-sound`, `darner-input`, `darner-loader`, `darner-pc`, `truekeys-*`, `darner`, `installer`).

### Fase C — Auditoria do Setup / Update & Teste Local
- [x] Gerar pacote local com `rebuild_installer.ps1` selecionando automaticamente a próxima tag livre (**`v2026.12.29.02`**) e bloqueando reuso acidental de tags já publicadas (`-AllowExistingTag` desativado por padrão).
- [x] Confirmar auditoria automática e manual de `GTAVI-ClickAndPlay-Setup.exe` e `GTAVI-Update.zip` (`home/` com apenas `home/truekeys.ini` no Setup, zero `home/` no Update e `.andcity-remove.txt` incluído; `Homestead v0.5.3` limpo).

### Fase D — Publicação no GitHub (`andsouzam/gtavi-releases`)
- [x] Conferir créditos atualizados nas notas da release (`Darner`, `Hustler`, `clancy-larp v3.1.3`, `tequila v0.8.2`, `Homestead v0.5.3`, `TrueKeys`, `Meritline v1.8.2`, `Menyoo DX12`, `MFG-Unlocker`, `dlssg_for_sm86`, `Vice Mapa`).
- [x] Publicar release com `publish_release.ps1 -ReleaseTag "v2026.12.29.02"` (validando `version.txt == ReleaseTag` e bloqueando sobrescrita de tags existentes sem `-AllowOverwrite`).
- [x] Validar via `https://api.github.com/repos/andsouzam/gtavi-releases/releases/latest` que `tag_name`, `draft=False` e os 3 assets (`GTAVI-ClickAndPlay-Setup.exe`, `GTAVI-Update.zip`, `SHA256SUMS.txt`) estão íntegros.
