//! Brazilian Portuguese (`pt-BR`) display helpers for runtime strings emitted by [`crate::coop`].

use crate::coop::COOP_QUICK_CHAT_PRESETS;

/// Brazilian Portuguese quick-chat presets corresponding 1:1 to [`COOP_QUICK_CHAT_PRESETS`].
pub const QUICK_CHAT_PRESETS_PT: &[&str] = &[
    "Entra aí! Bora!",
    "Me segue!",
    "Espera aí!",
    "Teleporta pra mim!",
    "Belo carro!",
    "Cuidado!",
];

/// Returns the quick-chat preset line for `idx`, translated to Portuguese when `pt` is true.
pub fn quick_chat_preset(idx: usize, pt: bool) -> &'static str {
    if pt {
        if let Some(&line) = QUICK_CHAT_PRESETS_PT.get(idx) {
            return line;
        }
    }
    COOP_QUICK_CHAT_PRESETS.get(idx).copied().unwrap_or("")
}

/// Translates known runtime Co-Op status, region, NAT, transport, and lobby strings to `pt-BR`.
pub fn localize_text(text: String, pt: bool) -> String {
    if !pt || text.is_empty() {
        return text;
    }
    if let Some((head, tail)) = text.split_once(" · ") {
        return format!("{} · {tail}", localize_segment(head));
    }
    localize_segment(&text)
}

fn localize_region_tokens(s: &str) -> String {
    let replaced = s
        .replace("Local LAN", "Rede local (LAN)")
        .replace("US-East", "EUA Leste")
        .replace("EU-Central", "Europa Central")
        .replace("AP-East", "Ásia-Pacífico")
        .replace("Custom", "Personalizado");
    if replaced == "SA" {
        return "América do Sul".to_owned();
    }
    if let Some(rest) = replaced.strip_prefix("SA (") {
        return format!("América do Sul ({rest}");
    }
    replaced.replace("-> SA", "-> América do Sul").replace("(SA)", "(América do Sul)")
}

fn localize_segment(s: &str) -> String {
    let exact = match s {
        "Idle" => Some("Inativo"),
        "Connecting..." => Some("Conectando..."),
        "Connected" => Some("Conectado"),
        "Starting session..." => Some("Iniciando sessão..."),
        "Finding lowest-ping relay (US / EU)..." => Some("Buscando relay com menor ping (EUA / UE)..."),
        "Set (Locked)" => Some("Definida (trancada)"),
        "None" => Some("Nenhuma"),
        "Open NAT" => Some("NAT aberta"),
        "Cone NAT (P2P OK)" => Some("NAT em cone (P2P OK)"),
        "Sequential NAT" => Some("NAT sequencial"),
        "Symmetric NAT (Relay)" => Some("NAT simétrica (Relay)"),
        "Detecting..." => Some("Detectando..."),
        "Auto (Best Ping)" => Some("Auto (Melhor ping)"),
        "Custom" => Some("Personalizado"),
        "Local LAN" => Some("Rede local (LAN)"),
        "Querying relay..." => Some("Consultando o relay..."),
        "Press Refresh to query public lobbies" => Some("Pressione Atualizar para buscar salas públicas"),
        "Relay changed — press Refresh to query public lobbies" => {
            Some("Relay alterado — pressione Atualizar para buscar salas públicas")
        }
        "Local Host" => Some("Host local"),
        "Hosting" => Some("Hospedando"),
        "Connecting" => Some("Conectando"),
        "Dedicated" => Some("Dedicado"),
        "Direct" => Some("Direta"),
        "Direct P2P" => Some("P2P direto"),
        _ => None,
    };
    if let Some(tr) = exact {
        return tr.to_owned();
    }
    if let Some(rest) = s.strip_prefix("Hosting Room ") {
        let rest = rest.replace(" — Share: ", " — Compartilhar: ");
        return format!("Hospedando sala {rest}");
    }
    if let Some(rest) = s.strip_prefix("Connected — Room ") {
        return format!("Conectado — Sala {rest}");
    }
    if let Some(rest) = s.strip_prefix("Connected — ")
        && rest.contains(" away (use Teleport to Friend!)")
    {
        let rest = rest
            .replace(" is ", " está a ")
            .replace(" away (use Teleport to Friend!)", " de distância (use Teleportar para amigo!)");
        return format!("Conectado — {rest}");
    }
    if let Some(rest) = s.strip_prefix("Connecting to ") {
        let rest = rest.replace(" (Room ", " (Sala ");
        return format!("Conectando a {rest}");
    }
    if let Some(rest) = s.strip_prefix("Querying ") {
        return format!("Consultando {rest}");
    }
    if let Some(rest) = s.strip_prefix("Custom (") {
        return format!("Personalizado ({rest}");
    }
    if let Some(rest) = s.strip_prefix("Dedicated ") {
        return format!("Dedicado {rest}");
    }
    if let Some(rest) = s.strip_prefix("Direct ") {
        return format!("Direta {rest}");
    }
    if s.starts_with("Auto") || s.starts_with("US-East") || s.starts_with("EU-Central") || s.starts_with("AP-East") || s == "SA" || s.starts_with("SA (") {
        return localize_region_tokens(s);
    }
    if let Some(rest) = s.strip_prefix("0 public lobbies on ") {
        let rest = rest.replace(" (private rooms need Room Code)", " (salas privadas precisam do código da sala)");
        return format!("0 salas públicas em {rest}");
    }
    if let Some(rest) = s.strip_prefix("Found 1 public lobby on ") {
        return format!("1 sala pública encontrada em {rest}");
    }
    if let Some(rest) = s.strip_prefix("Found ") {
        if let Some((count, tail)) = rest.split_once(" servers/lobbies (")
            && let Some((ded, src)) = tail.split_once(" dedicated) on ")
        {
            return format!("{count} servidores/salas encontrados ({ded} dedicados) em {src}");
        }
        if let Some((count, src)) = rest.split_once(" public lobbies on ") {
            return format!("{count} salas públicas encontradas em {src}");
        }
    }
    if let Some(rest) = s.strip_prefix("1 friend is ")
        && let Some((dist, _)) = rest.split_once(" away —")
    {
        return format!("1 amigo está a {dist} de distância — use Teleportar para amigo ou Chamar todos!");
    }
    if let Some((count, rest)) = s.split_once(" friends > 150 m away (nearest: ")
        && let Some((dist, _)) = rest.split_once(") —")
    {
        return format!("{count} amigos a mais de 150 m (mais próximo: {dist}) — use Chamar todos!");
    }
    s.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_chat_pt_matches_upstream_count() {
        assert_eq!(QUICK_CHAT_PRESETS_PT.len(), COOP_QUICK_CHAT_PRESETS.len());
        assert_eq!(quick_chat_preset(0, false), "Hop in! Let's roll!");
        assert_eq!(quick_chat_preset(0, true), "Entra aí! Bora!");
        assert_eq!(quick_chat_preset(5, true), "Cuidado!");
    }

    #[test]
    fn localize_text_translates_runtime_statuses() {
        assert_eq!(localize_text("Idle".into(), false), "Idle");
        assert_eq!(localize_text("Idle".into(), true), "Inativo");
        assert_eq!(localize_text("Connected · K7M-9P2 · 18 ms".into(), true), "Conectado · K7M-9P2 · 18 ms");
        assert_eq!(localize_text("Open NAT".into(), true), "NAT aberta");
        assert_eq!(localize_text("Auto -> SA (24ms)".into(), true), "Auto -> América do Sul (24ms)");
        assert_eq!(localize_text("Set (Locked)".into(), true), "Definida (trancada)");
        assert_eq!(localize_text("Direct 15ms".into(), true), "Direta 15ms");
        assert_eq!(
            localize_text("Press Refresh to query public lobbies".into(), true),
            "Pressione Atualizar para buscar salas públicas"
        );
        assert_eq!(
            localize_text("Found 3 servers/lobbies (1 dedicated) on relay".into(), true),
            "3 servidores/salas encontrados (1 dedicados) em relay"
        );
        assert_eq!(
            localize_text("1 friend is 240 m away — use Teleport to Friend or Summon All!".into(), true),
            "1 amigo está a 240 m de distância — use Teleportar para amigo ou Chamar todos!"
        );
    }
}
