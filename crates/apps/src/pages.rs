//! The pages of the settings app, for itself and for the launcher, which finds them too.

use kit::IconName;

pub struct Page {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: IconName,
    /// What else it is found by: the names of its rows.
    pub words: &'static str,
    /// What stays with Windows, and its address there.
    pub windows: &'static [(&'static str, &'static str)],
}

pub const PAGES: [Page; 14] = [
    Page { id: "display", name: m!("Tela"), icon: IconName::Monitor, words: m!("resolução taxa de atualização escala brilho monitor"),
        windows: &[(m!("Posição dos monitores"), "ms-settings:display"), (m!("Luz noturna"), "ms-settings:nightlight"), (m!("HDR e cores"), "ms-settings:display-advanced")] },
    Page { id: "sound", name: m!("Som"), icon: IconName::Volume2, words: m!("volume saída entrada microfone alto-falante fone aplicativos comunicação chamadas sons do sistema"),
        windows: &[(m!("Todos os aparelhos de som"), "ms-settings:sound-devices"), (m!("Formato e efeitos"), "ms-settings:sound")] },
    Page { id: "network", name: m!("Rede"), icon: IconName::Wifi, words: m!("wi-fi internet cabo endereço ip dns"),
        windows: &[(m!("Redes salvas"), "ms-settings:network-wifi"), ("VPN", "ms-settings:network-vpn"), ("Proxy", "ms-settings:network-proxy"), (m!("Cabo"), "ms-settings:network-ethernet")] },
    Page { id: "devices", name: m!("Bluetooth e dispositivos"), icon: IconName::Bluetooth, words: m!("parear mouse ponteiro velocidade roda botão teclado repetição touchpad canhoto reprodução automática controle gamepad joy"),
        windows: &[("Touchpad", "ms-settings:devices-touchpad"), (m!("USB e reprodução automática"), "ms-settings:autoplay")] },
    Page { id: "printers", name: m!("Impressoras"), icon: IconName::Printer, words: m!("imprimir fila documento padrão scanner"),
        windows: &[(m!("Adicionar uma impressora"), "ms-settings:printers")] },
    Page { id: "apps", name: m!("Aplicativos"), icon: IconName::Package, words: m!("programas instalados desinstalar atualizar instalar winget padrão abrir com recursos do windows dism"),
        windows: &[(m!("Aplicativos instalados"), "ms-settings:appsfeatures"), (m!("Aplicativos padrão"), "ms-settings:defaultapps"), (m!("Recursos opcionais"), "ms-settings:optionalfeatures")] },
    Page { id: "look", name: m!("Aparência"), icon: IconName::Palette, words: m!("personalização papel de parede modo escuro claro cor de destaque transparência cantos texto"),
        windows: &[(m!("Tela de bloqueio"), "ms-settings:lockscreen"), (m!("Cor de destaque do Windows"), "ms-settings:colors"), (m!("Sons"), "ms-settings:sound"), (m!("Slides no papel de parede"), "ms-settings:personalization-background")] },
    Page { id: "dock", name: m!("Dock"), icon: IconName::PanelBottom, words: m!("barra de tarefas estilo modelo forma ilhas lado posição esconder tamanho ícones relógio segundos data bateria porcentagem janelas teclas alt+tab encaixar mosaico bandeja"),
        windows: &[(m!("Barra de tarefas do Windows"), "ms-settings:taskbar")] },
    Page { id: "power", name: m!("Energia e bateria"), icon: IconName::BatteryFull, words: m!("suspender desligar a tela modo de energia desempenho economia hibernação"),
        windows: &[(m!("Uso da bateria"), "ms-settings:batterysaver-usagedetails"), (m!("Economia de energia"), "ms-settings:powersleep")] },
    Page { id: "language", name: m!("Data, idioma e teclado"), icon: IconName::Languages, words: m!("hora fuso horário relógio região formato layout ntp sincronizar"),
        windows: &[(m!("Data, hora e fuso"), "ms-settings:dateandtime"), (m!("Região e formatos"), "ms-settings:regionformatting"), (m!("Idiomas e teclados"), "ms-settings:regionlanguage")] },
    Page { id: "notices", name: m!("Notificações"), icon: IconName::Bell, words: m!("avisos não perturbe aplicativos"),
        windows: &[(m!("Horários e prioridades"), "ms-settings:notifications"), (m!("Foco"), "ms-settings:quiethours")] },
    Page { id: "access", name: m!("Acessibilidade"), icon: IconName::Eye, words: m!("animações movimento tamanho do texto lupa narrador teclado na tela contraste"),
        windows: &[(m!("Contraste"), "ms-settings:easeofaccess-highcontrast"), (m!("Filtros de cor"), "ms-settings:easeofaccess-colorfilter"), (m!("Ponteiro maior"), "ms-settings:easeofaccess-mousepointer"), (m!("Teclas de aderência"), "ms-settings:easeofaccess-keyboard")] },
    Page { id: "agents", name: m!("Agentes"), icon: IconName::Sparkles, words: m!("ia inteligência artificial assistente mcp permissão acesso registro"),
        windows: &[(m!("Permissões de aplicativos"), "ms-settings:privacy")] },
    Page { id: "about", name: m!("Sobre e armazenamento"), icon: IconName::Info, words: m!("este pc nome versão do windows processador memória disco unidade placa de vídeo"),
        windows: &[("Windows Update", "ms-settings:windowsupdate"), (m!("Limpeza de armazenamento"), "ms-settings:storagesense"), (m!("Ativação"), "ms-settings:activation"), (m!("Renomear o PC"), "ms-settings:about")] },
];

impl Page {
    /// Holds to every word of `wanted`, which is folded, in any order.
    pub fn holds(&self, wanted: &str) -> bool {
        let all = crate::fold(&format!("{} {}", lang::say(self.name), lang::say(self.words)));
        let theirs = self.windows.iter().map(|w| crate::fold(lang::say(w.0))).collect::<Vec<_>>().join(" ");
        wanted.split_whitespace().all(|w| all.contains(w) || theirs.contains(w))
    }
}

/// The pages that answer `query`, which is folded, the best first: by their name, or by words that begin as each one typed.
pub fn find(query: &str) -> Vec<(u32, usize)> {
    let query = query.trim();
    if query.chars().count() < 2 {
        return Vec::new();
    }
    let mut found: Vec<_> = PAGES.iter().enumerate().filter_map(|(i, p)| {
        let by_word = || {
            let words = crate::fold(lang::say(p.words));
            query.split_whitespace().all(|q| words.split_whitespace().any(|w| w.starts_with(q))).then_some(20)
        };
        Some((crate::score(&crate::fold(lang::say(p.name)), query).or_else(by_word)?, i))
    }).collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_found_by_what_is_on_it() {
        let found = |t: &str| PAGES.iter().filter(|p| p.holds(&crate::fold(t))).map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(found("resolucao"), ["display"]);
        assert_eq!(found("Papel de Parede"), ["look"]);
        assert_eq!(found("proxy"), ["network"]);
        assert_eq!(found("teclado"), ["devices", "language", "access"]);
        assert_eq!(found("").len(), PAGES.len());
    }

    #[test]
    fn the_ways_to_windows_are_pages_of_its_settings() {
        for p in &PAGES {
            assert!(!p.windows.is_empty() && p.windows.iter().all(|w| w.1.starts_with("ms-settings:")), "{}", p.id);
        }
    }

    #[test]
    fn the_launcher_finds_a_page_by_its_name_first() {
        let found = |t: &str| find(&crate::fold(t)).into_iter().map(|(_, i)| PAGES[i].id).collect::<Vec<_>>();
        assert_eq!(found("som"), ["sound"]);
        assert_eq!(found("resolução"), ["display"]);
        assert_eq!(found("papel de par"), ["look"]);
        assert_eq!(found("tela")[0], "display");
        assert!(found("t").is_empty() && found("  ").is_empty() && found("firefox").is_empty());
    }
}
