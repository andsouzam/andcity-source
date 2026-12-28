//! Darner's settings for the optional native NGX neural pass.
use crate::panels::f1::base::gpu::dlss::neural::{self as nr, DEFAULTS, Options};
use std::path::Path;
use std::sync::Mutex;

static CURRENT: Mutex<Options> = Mutex::new(DEFAULTS);
const ROWS: &[(&str, &str, &str)] = &[
    (
        "enabled",
        "Enable DLSS 5",
        "Turns on NVIDIA's DLSS 5 neural rendering. After the frame has been upscaled, an AI model works on the finished picture and adjusts its tone and fine detail; the rows below set how much. It costs extra GPU time, so expect fewer frames per second. It needs DLSS as the upscaler, or FSR or DittoSR with frame generation on. If NVIDIA's library refuses (card, driver or model too old), the picture stays as it is without it and the status line says why. Experimental. Default: Off.",
    ),
    (
        "passes",
        "NR Passes",
        "How many times DLSS 5 goes over each picture, 1 to 10. Every pass works on the result of the one before, so the effect gets stronger; the settings below count for each pass. Each pass costs about as much of the card's time and memory as the first, so frames per second drop with every step. More than 2 can look overdone: lower NR Intensity then. If the card has no room for all of them, the ones that fit are used. Changing it reloads the model, so expect a short hitch. Default: 1.",
    ),
    (
        "preset",
        "NR Preset",
        "Which of NVIDIA's four neural models (0 to 3) does the work. AndCity passes the number straight through and has no names for them, so try each in the same spot and keep the one you like. Changing it reloads the model, so expect a short hitch. If the picture looks wrong, go back to 0. Default: 0.",
    ),
    (
        "style",
        "NR Style",
        "The look variant (0 to 3) NVIDIA's model applies. Preset picks the model, Style picks how its result looks, and Intensity decides how much of it you get. AndCity has no names for the four; compare them standing still in a bright scene and keep the one you like. Default: 1.",
    ),
    (
        "intensity",
        "NR Intensity",
        "How strongly the neural result is blended into the picture, 0% to 100%. 100% is the full effect. Lower it if the picture looks over-processed or too different from normal DLSS. At 0% nothing visible changes but the pass still costs performance; to get rid of it, turn Enable DLSS 5 off. Default: 100%.",
    ),
    (
        "tone",
        "NR Local Tone",
        "How much the model may lighten or darken parts of the picture area by area to balance contrast, for example a face in shadow next to a bright window. Higher gives more even, punchier lighting; lower keeps the game's own lighting. At 0% no local tone changes are made. Default: 100%.",
    ),
    (
        "color",
        "NR Color Tone",
        "How much of DLSS 5's own change to the colors you get. 100% is the model's full color look. Lower it if skin, sky or lights turn too warm, too cold or too strong in color. At 0% the game's own colors stay and DLSS 5 only changes light and fine detail. It does not make DLSS 5 cheaper. Below 100% the picture takes one more small step on the card, and going to or from 100% reloads the model, so expect a short hitch. Default: 100%.",
    ),
    (
        "lights",
        "NR Keep Lights",
        "DLSS 5 can turn bright lamps, signs and HDR highlights dimmer and greyer. On: what is bright keeps at least 95% of its own brightness and its color; the rest of the picture stays as DLSS 5 made it. Off: DLSS 5's result is shown as it is. Default: Off.",
    ),
    (
        "structure",
        "NR Local Structure",
        "How much the model may restore and sharpen fine detail such as textures, edges, hair and fabric. Higher is crisper; too high can look crunchy or over-sharpened. Lower is softer and closer to plain DLSS. At 0% no detail changes are made. Skin has its own row below. Default: 100%.",
    ),
    (
        "skin",
        "NR Skin Structure",
        "The same detail control as Local Structure, but only for skin. Auto lets NVIDIA's model choose its own value, which suits most people. Pick a percentage if skin looks too smooth and waxy (raise it) or too grainy and overdone (lower it). Default: Auto.",
    ),
    (
        "mask",
        "NR Automatic Mask",
        "Asks the model to work out for itself where its effect belongs in the picture, instead of treating every pixel the same. Try it if parts of the picture look processed that should not be. If you see odd patches or edges that flicker, turn it off. Default: Off.",
    ),
    (
        "ui",
        "NR UI Correction",
        "Tells the model the picture contains interface (HUD, menus, subtitles) so it tries to keep that from being altered. Turn it on if text or icons look warped, smeared or shimmering with DLSS 5 on. Default: Off.",
    ),
];
pub(super) fn rows() -> impl Iterator<Item = &'static str> {
    ROWS.iter().map(|r| r.0)
}
fn idx(k: &str) -> usize {
    ROWS.iter().position(|r| r.0 == k).expect("known NR row")
}
pub(super) fn label(k: &str) -> String {
    let pt = !crate::panels::f1::base::core::i18n::language().starts_with("en");
    if pt {
        let s = match k {
            "enabled" => "Ativar DLSS 5 (Neural Rendering)",
            "passes" => "Passagens do DLSS 5 (NR)",
            "preset" => "Modelo do DLSS 5 (NR)",
            "style" => "Estilo do DLSS 5 (NR)",
            "intensity" => "Intensidade do DLSS 5 (NR)",
            "tone" => "Tom local do DLSS 5 (NR)",
            "color" => "Tom de cor do DLSS 5 (NR)",
            "lights" => "Manter brilho das luzes (DLSS 5)",
            "structure" => "Nitidez estrutural do DLSS 5 (NR)",
            "skin" => "Detalhes de pele do DLSS 5 (NR)",
            "mask" => "Máscara automática do DLSS 5 (NR)",
            "ui" => "Proteção de interface (HUD) no DLSS 5",
            _ => ROWS[idx(k)].1,
        };
        return s.into();
    }
    ROWS[idx(k)].1.into()
}

fn help_text(k: &str) -> String {
    let pt = !crate::panels::f1::base::core::i18n::language().starts_with("en");
    if pt {
        let s = match k {
            "enabled" => "Ativa o DLSS 5 Neural Rendering da NVIDIA sobre a imagem final. Aplica o modelo neural configurado em Estilo e Passagens abaixo para ajustar iluminação, contraste e microdetalhes. Tem custo extra de GPU. Padrão: Off.",
            "passes" => "Quantas vezes o modelo neural do DLSS 5 processa cada imagem (de 1 a 10 passagens). Cada passagem aplica novamente o efeito sobre o quadro anterior e consome mais tempo de GPU e VRAM. Alterar esta opção recarrega o modelo neural. Padrão: 1.",
            "preset" => "Qual dos quatro modelos neurais da NVIDIA (0 a 3) é executado no DLSS 5. Alterar recarrega o modelo brevemente. Padrão: 0.",
            "style" => "Variante visual (0 a 3) aplicada pelo modelo DLSS 5 Neural Rendering. O Modelo escolhe a rede neural, o Estilo define o visual resultante e a Intensidade ajusta o quanto do efeito entra na imagem. Padrão: 1.",
            "intensity" => "O quanto do resultado do DLSS 5 é misturado à imagem final (0% a 100%). Reduza se o visual ficar processado demais. Padrão: 100%.",
            "tone" => "Quanto o modelo pode equilibrar áreas claras e escuras localmente na cena (0% a 100%). Padrão: 100%.",
            "color" => "Quanto da alteração de cor própria do DLSS 5 entra na cena (0% a 100%). Em 0% mantém exatamente as cores originais do jogo. Padrão: 100%.",
            "lights" => "O DLSS 5 pode escurecer ou acinzentar faróis, letreiros, postes e luzes HDR. Ligado: pontos muito brilhantes mantêm pelo menos 95% do brilho e da cor originais; o restante segue o modelo neural. Padrão: Off.",
            "structure" => "Nível de realce de texturas, bordas, cabelos e tecidos pelo DLSS 5 (0% a 100%). Padrão: 100%.",
            "skin" => "Controle de microdetalhes específico para pele (Auto ou 0% a 100%). Padrão: Auto.",
            "mask" => "Pede ao modelo para decidir automaticamente onde aplicar mais efeito na imagem. Desligue se notar áreas cintilando. Padrão: Off.",
            "ui" => "Avisa ao modelo que há HUD/menus/legendas na tela para evitar artefatos em textos e ícones. Padrão: Off.",
            _ => ROWS[idx(k)].2,
        };
        return s.into();
    }
    ROWS[idx(k)].2.into()
}
fn choices(k: &str) -> Vec<String> {
    match k {
        "preset" | "style" => (0..4).map(|i| i.to_string()).collect(),
        "passes" => (1..=nr::MOST_PASSES).map(|i| i.to_string()).collect(),
        "enabled" | "lights" | "mask" | "ui" => vec!["Off".into(), "On".into()],
        _ => {
            let mut result = Vec::new();
            if k == "skin" {
                result.push("Auto".into())
            }
            result.extend((0..=20).map(|n| format!("{}%", n * 5)));
            result
        }
    }
}
/// Whether it is on is a setting of this program (`neural_rendering`); the rest is in `dlss5.ini`, as Darner has it.
const ENABLED: &str = "neural_rendering";
fn enabled() -> usize {
    crate::settings::shown().iter().find(|o| o.def.key == ENABLED).map_or(0, |o| match &o.fixed {
        Some((value, _)) => usize::from(value == "on"),
        None => o.pick.unwrap_or(0),
    })
}
fn get(o: Options, k: &str) -> usize {
    let level = |v: f32| (v * 20.).round() as usize;
    match k {
        "passes" => o.passes.saturating_sub(1) as usize,
        "preset" => o.preset as usize,
        "style" => o.style as usize,
        "intensity" => level(o.intensity),
        "tone" => level(o.tone),
        "color" => level(o.color),
        "lights" => o.lights as usize,
        "structure" => level(o.structure),
        "skin" => {
            if o.skin < 0. {
                0
            } else {
                1 + level(o.skin)
            }
        }
        "mask" => o.mask as usize,
        "ui" => o.ui as usize,
        _ => 0,
    }
}
fn put(o: &mut Options, k: &str, i: usize) -> bool {
    if !rows().any(|r| r == k) || i >= choices(k).len() {
        return false;
    }
    let v = i as f32 / 20.;
    match k {
        "enabled" => {}
        "passes" => o.passes = i as u32 + 1,
        "preset" => o.preset = i as u32,
        "style" => o.style = i as u32,
        "intensity" => o.intensity = v,
        "tone" => o.tone = v,
        "color" => o.color = v,
        "lights" => o.lights = i == 1,
        "structure" => o.structure = v,
        "skin" => o.skin = if i == 0 { -1. } else { (i - 1) as f32 / 20. },
        "mask" => o.mask = i == 1,
        "ui" => o.ui = i == 1,
        _ => return false,
    }
    true
}

pub(super) struct Row {
    pub values: Vec<String>,
    pub at: usize,
    pub help: String,
}
pub(super) fn default_index(key:&str)->usize {get(DEFAULTS,key)}
pub(super) fn row(key: &str) -> Row {
    let o = *CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    Row {
        values: choices(key),
        at: if key == "enabled" { enabled() } else { get(o, key) },
        help: help_text(key),
    }
}
fn encode(o: Options) -> String {
    rows()
        .filter(|k| *k != "enabled")
        .map(|k| format!("{k} = {}\n", choices(k)[get(o, k)]))
        .collect()
}
fn decode(s: &str) -> Options {
    let mut o = DEFAULTS;
    for line in s.lines() {
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            if let Some(i) = choices(k)
                .iter()
                .position(|item| item.eq_ignore_ascii_case(v.trim()))
            {
                put(&mut o, k, i);
            }
        }
    }
    o
}
pub(super) fn load(path: &Path) {
    let o = std::fs::read_to_string(path.with_file_name("dlss5.ini"))
        .map(|s| decode(&s))
        .unwrap_or(DEFAULTS);
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = o;
    nr::configure(o);
}
pub(super) fn set(path: &Path, key: &str, index: Option<usize>) -> Result<(), String> {
    if key == "enabled" {
        return crate::settings::choose(ENABLED, index);
    }
    let mut guard = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    let mut o = *guard;
    if !put(&mut o, key, index.unwrap_or_else(|| get(DEFAULTS, key))) {
        return Err("Invalid neural option".into());
    }
    super::save(&path.with_file_name("dlss5.ini"), &encode(o))
        .map_err(|e| format!("Cannot save DLSS 5 settings: {e}"))?;
    *guard = o;
    nr::configure(o);
    Ok(())
}
#[test]
fn every_neural_choice_round_trips() {
    for k in rows().filter(|k| *k != "enabled") {
        for i in 0..choices(k).len() {
            let mut o = DEFAULTS;
            assert!(put(&mut o, k, i));
            assert_eq!(decode(&encode(o)), o);
            assert_eq!(get(o, k), i);
        }
    }
    assert_eq!(
        decode("skin = nan\nintensity = 500%\npreset = 99\npasses = 0\npasses = 11"),
        DEFAULTS
    );
}
