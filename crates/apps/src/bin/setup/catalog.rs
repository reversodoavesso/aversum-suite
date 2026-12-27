//! The programs of the suite as the user chooses them, and the apps of Windows that they can stand in for.

use std::path::{Path, PathBuf};

use kit::IconName;

/// Built name, installed name, what Windows calls it, icon and name in the Start menu, for each program. See the file.
const PROGRAMS: &str = include_str!("../../../programs.txt");

/// The built name of the file manager. It is not in the list: it is kept in a folder of its own.
pub const FILES: &str = "suitefiles";

pub struct Item {
    pub id: &'static str,
    pub icon: IconName,
    pub name: &'static str,
    pub about: &'static str,
    /// What it does in the place of Windows, for those that do more than open: `None` shows no switch.
    pub takes: Option<&'static str>,
    /// Part of the small choice.
    pub essential: bool,
}

const fn item(id: &'static str, icon: IconName, name: &'static str, about: &'static str) -> Item {
    Item { id, icon, name, about, takes: None, essential: false }
}

impl Item {
    const fn takes(mut self, what: &'static str) -> Self {
        self.takes = Some(what);
        self
    }

    const fn essential(mut self) -> Self {
        self.essential = true;
        self
    }
}

pub struct Group {
    pub name: &'static str,
    pub items: &'static [Item],
}

pub const GROUPS: [Group; 5] = [
    Group { name: m!("Área de trabalho"), items: &[
        item("dock", IconName::PanelBottom, m!("Dock"), m!("Barra com os aplicativos, busca, ajustes rápidos e janelas lado a lado"))
            .takes(m!("Abre com o Windows, no lugar da barra de tarefas")).essential(),
        item(FILES, IconName::Folder, m!("Arquivos"), m!("Pastas, abas, prévias e compactados")).takes(m!("Abre as pastas e atende Win+E, no lugar do Explorador")).essential(),
        item("lock", IconName::Lock, m!("Tela de bloqueio"), m!("Relógio, data e bateria quando o computador fica parado")).takes(m!("Entra no lugar da proteção de tela. A senha continua sendo a do Windows")),
    ] },
    Group { name: m!("Sistema"), items: &[
        item("settings", IconName::SlidersHorizontal, m!("Ajustes"), m!("Tela, som, rede, aparência e aplicativos")).essential(),
        item("tasks", IconName::Activity, m!("Tarefas"), m!("O que está aberto e quanto usa do computador")).essential(),
        item("admin", IconName::Wrench, m!("Administração"), m!("Dispositivos, discos, eventos, registro e tarefas agendadas")),
        item("agent", IconName::Sparkles, m!("Acesso para agentes"), m!("Deixa um agente de IA usar os aplicativos que você permitir nos Ajustes")),
        item("terminal", IconName::Terminal, "Terminal", m!("PowerShell, Prompt e Linux em abas")).essential(),
    ] },
    Group { name: m!("Documentos"), items: &[
        item("editor", IconName::FileText, m!("Editor de texto"), m!("Textos simples e código")).takes(m!("Aparece como opção para textos")).essential(),
        item("pdf", IconName::BookOpen, m!("Leitor de PDF"), m!("Lê, busca, copia e imprime")).takes(m!("Aparece como opção para PDF")).essential(),
        item("notes", IconName::FilePen, m!("Notas"), m!("Anotações que se guardam sozinhas")),
        item("planner", IconName::CalendarDays, m!("Calendário"), m!("Compromissos e agendas da internet")).takes(m!("Aparece como opção para arquivos de agenda")),
        item("fonts", IconName::Type, m!("Fontes"), m!("Vê, instala e remove letras")).takes(m!("Aparece como opção para fontes")),
        item("calculator", IconName::Calculator, m!("Calculadora"), m!("Contas, conversões e histórico")).takes(m!("Atende a tecla de calculadora do teclado")).essential(),
    ] },
    Group { name: m!("Imagem e som"), items: &[
        item("viewer", IconName::Image, m!("Imagens"), m!("Vê e edita fotos")).takes(m!("Aparece como opção para imagens")).essential(),
        item("player", IconName::Play, m!("Vídeo e música"), m!("Toca filmes e músicas, com legendas")).takes(m!("Aparece como opção para vídeos e músicas")).essential(),
        item("draw", IconName::Paintbrush, m!("Desenho"), m!("Lápis, formas e texto sobre um papel ou uma imagem")),
        item("camera", IconName::Camera, m!("Câmera"), m!("Fotos e vídeos da webcam")),
        item("recorder", IconName::Mic, m!("Gravador de som"), m!("Grava o microfone ou o que está tocando")),
        item("clock", IconName::Clock, m!("Relógio"), m!("Alarmes, cronômetro e foco")),
    ] },
    Group { name: m!("Internet"), items: &[
        item("browser", IconName::Globe, "Rumo", m!("Navegador com cofre de senhas")).takes(m!("Aparece como opção de navegador")),
        item("downloads", IconName::Download, m!("Downloads"), m!("Arquivos da web e torrents")).takes(m!("Aparece como opção para torrents e links magnéticos")),
        item("nearby", IconName::Send, m!("Enviar por perto"), m!("Passa arquivos para aparelhos na mesma rede")),
    ] },
];

pub fn items() -> impl Iterator<Item = &'static Item> {
    GROUPS.iter().flat_map(|g| g.items)
}

/// A program with our look that is not of the suite: it has a licence and a version of its own, in a folder beside the suite's. The setup
/// brings it only when the user asks for it, and touches no other file of that folder: the user may keep some there.
pub struct Beside {
    pub item: Item,
    /// The name of the group it is shown in.
    pub group: &'static str,
    folder: &'static str,
    /// The name of each file in a version, and in its folder. The first is the one that opens.
    pub files: &'static [(&'static str, &'static str)],
}

pub const BESIDE: &[Beside] = &[Beside {
    item: item("reelioz", IconName::Film, "Reelioz", m!("Filmes, séries, livros e música numa só biblioteca")),
    group: m!("Imagem e som"),
    folder: "Reelioz",
    files: &[
        ("reelioz.exe", "Reelioz.exe"),
        ("reelioz-license.txt", "LICENSE.txt"),
        ("reelioz-notices.md", "THIRD_PARTY_NOTICES.md"),
        ("reelioz-fork-notes.md", "FORK_NOTES.md"),
        ("reelioz-libraries.txt", "LIBRARIES.txt"),
    ],
}];

pub fn find_beside(id: &str) -> Option<&'static Beside> {
    BESIDE.iter().find(|b| b.item.id == id)
}

impl Beside {
    /// Its folder, next to `root`.
    pub fn home(&self, root: &Path) -> PathBuf {
        root.with_file_name(self.folder)
    }

    /// Where the program is, or will be.
    pub fn program(&self, root: &Path) -> PathBuf {
        self.home(root).join(self.files[0].1)
    }

    /// The program, when it is installed next to `root`.
    pub fn installed(&self, root: &Path) -> Option<PathBuf> {
        Some(self.program(root)).filter(|p| p.is_file())
    }
}

/// The files of a program: its built name and where it is kept under the suite's folder. The first is the one that opens.
pub fn files(id: &str) -> Vec<(String, PathBuf)> {
    if id == FILES {
        return vec![
            (format!("{FILES}.exe"), Path::new("current").join(format!("{}.exe", apps::SUITE))),
            (format!("{FILES}-elevated.exe"), Path::new("current").join(format!("{FILES}-elevated.exe"))),
        ];
    }
    let own = lines().filter(|l| l[0] == id).map(|l| (format!("{id}.exe"), l[1].replace("{}", apps::SUITE).into()));
    // The dock hides Windows' taskbar only with the program beside it that brings the taskbar back if the dock dies.
    let guard = (id == "dock").then(|| (format!("{FILES}-shellguard.exe"), format!("{FILES}-shellguard.exe").into()));
    own.chain(guard).collect()
}

fn lines() -> impl Iterator<Item = [&'static str; 5]> {
    PROGRAMS.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('|').map(str::trim).collect::<Vec<_>>().try_into().ok())
}

/// The program that opens, when it is installed in `root`.
pub fn installed(root: &Path, id: &str) -> Option<PathBuf> {
    files(id).first().map(|(_, to)| root.join(to)).filter(|p| p.is_file())
}

/// Where it is kept and its name in the Start menu, of the programs that show there.
pub fn shown() -> impl Iterator<Item = (PathBuf, &'static str)> {
    let files = (files(FILES).swap_remove(0).1, m!("Arquivos"));
    lines().filter(|l| l[4] != "-").map(|l| (l[1].replace("{}", apps::SUITE).into(), l[4])).chain([files])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    /// Nothing of the user's is in it.
    Low,
    /// Something is lost or stops working that some will miss.
    Medium,
    /// What the user wrote can be lost.
    High,
}

/// An app that comes with Windows and that Windows lets a user take away.
pub struct Native {
    /// Its package.
    pub package: &'static str,
    pub name: &'static str,
    /// The program of ours that does its work.
    pub ours: Option<&'static str>,
    pub risk: Risk,
    /// What the user has to know before.
    pub lost: &'static str,
}

const fn native(package: &'static str, name: &'static str, ours: Option<&'static str>, risk: Risk, lost: &'static str) -> Native {
    Native { package, name, ours, risk, lost }
}

/// Not here, for the PC needs them: Explorer, Edge and its WebView2 (our browser and other programs are drawn with it), the Store, the
/// Settings, Windows Security and the Start menu. Neither is the snipping tool: nothing of ours answers its key.
pub const NATIVES: &[Native] = &[
    native("Microsoft.WindowsCalculator", m!("Calculadora"), Some("calculator"), Risk::Low, m!("O histórico de contas se perde.")),
    native("Microsoft.WindowsCamera", m!("Câmera"), Some("camera"), Risk::Low, m!("As fotos e os vídeos ficam. Outro programa que abra a Câmera do Windows deixa de abrir.")),
    native("Microsoft.WindowsSoundRecorder", m!("Gravador de Som"), Some("recorder"), Risk::Medium, m!("Confira antes se as gravações estão em Documentos: as de versões antigas ficam dentro do aplicativo e se perdem.")),
    native("Microsoft.ZuneMusic", m!("Reprodutor Multimídia"), Some("player"), Risk::Medium, m!("Os arquivos ficam. As listas de reprodução guardadas nele se perdem.")),
    native("Microsoft.Windows.Photos", m!("Fotos"), Some("viewer"), Risk::Medium, m!("As fotos ficam. Os álbuns e projetos feitos nele se perdem.")),
    native("Microsoft.Paint", "Paint", Some("draw"), Risk::Low, m!("Os desenhos salvos ficam.")),
    native("Microsoft.WindowsNotepad", m!("Bloco de Notas"), Some("editor"), Risk::High, m!("O texto de abas que nunca foi salvo em arquivo se perde.")),
    native("Microsoft.WindowsAlarms", m!("Relógio"), Some("clock"), Risk::Medium, m!("Os alarmes e temporizadores criados nele se perdem e não tocam mais.")),
    native("Microsoft.MicrosoftStickyNotes", m!("Notas Autoadesivas"), Some("notes"), Risk::High, m!("As notas que não foram sincronizadas com uma conta Microsoft se perdem.")),
    native("Microsoft.WindowsTerminal", m!("Terminal do Windows"), Some("terminal"), Risk::Medium, m!("Os perfis e ajustes dele se perdem. O Windows volta a usar a janela preta antiga nos comandos.")),
    native("Microsoft.Copilot", "Copilot", None, Risk::Low, m!("Continua disponível no navegador.")),
    native("Microsoft.BingNews", m!("Notícias"), None, Risk::Low, m!("Nada seu fica nele.")),
    native("Microsoft.BingWeather", m!("Clima"), None, Risk::Low, m!("Os lugares escolhidos se perdem.")),
    native("Microsoft.MicrosoftSolitaireCollection", "Solitaire", None, Risk::Medium, m!("O progresso sem conta Microsoft se perde.")),
    native("Clipchamp.Clipchamp", "Clipchamp", None, Risk::Medium, m!("Os projetos que só estão neste computador se perdem.")),
    native("Microsoft.MicrosoftOfficeHub", m!("Microsoft 365 (atalho)"), None, Risk::Low, m!("É só a porta de entrada. Word e Excel instalados ficam.")),
    native("Microsoft.WindowsFeedbackHub", m!("Hub de Comentários"), None, Risk::Low, m!("Nada seu fica nele.")),
    native("Microsoft.GetHelp", m!("Obter Ajuda"), None, Risk::Medium, m!("As soluções de problemas do Windows abrem por ele.")),
    native("Microsoft.Getstarted", m!("Dicas"), None, Risk::Low, m!("Nada seu fica nele.")),
    native("Microsoft.WindowsMaps", m!("Mapas"), None, Risk::Low, m!("Os mapas baixados se perdem.")),
    native("Microsoft.PowerAutomateDesktop", "Power Automate", None, Risk::Medium, m!("Os fluxos deixam de rodar neste computador.")),
    native("Microsoft.Todos", "To Do", None, Risk::Low, m!("As tarefas ficam na conta Microsoft.")),
    native("Microsoft.YourPhone", m!("Vincular ao Celular"), None, Risk::Low, m!("O celular deixa de aparecer no computador.")),
];

pub fn find_native(package: &str) -> Option<&'static Native> {
    NATIVES.iter().find(|n| n.package == package)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_program_can_be_chosen() {
        for l in PROGRAMS.lines().filter(|l| !l.starts_with('#')) {
            let cells: Vec<_> = l.split('|').map(str::trim).collect();
            assert_eq!(cells.len(), 5, "{l}");
            assert!(cells[0] == "setup" || items().any(|i| i.id == cells[0]), "{} is not offered", cells[0]);
        }
        for i in items() {
            assert!(!files(i.id).is_empty(), "{}", i.id);
            assert_eq!(items().filter(|o| o.id == i.id).count(), 1, "{}", i.id);
        }
        assert!(shown().any(|(file, name)| file == Path::new(&format!("{} Calculator.exe", apps::SUITE)) && name == "Calculadora"));
        assert!(shown().all(|(_, name)| name != "-"));
    }

    #[test]
    fn a_program_beside_the_suite_is_only_found_where_it_is() {
        let dir = std::env::temp_dir().join(format!("suite-beside-{}", std::process::id()));
        let root = dir.join(apps::SUITE);
        for b in BESIDE {
            assert!(GROUPS.iter().any(|g| g.name == b.group) && items().all(|i| i.id != b.item.id), "{}", b.item.id);
            assert_eq!(b.installed(&root), None);
            let file = b.program(&root);
            assert_eq!(b.home(&root).parent(), Some(&*dir));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "").unwrap();
            assert_eq!(b.installed(&root), Some(file));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_the_pc_needs_is_never_offered() {
        let kept = ["Edge", "WebView", "WindowsStore", "SecHealth", "immersivecontrolpanel", "StartMenu", "ShellExperience", "AppInstaller", "ScreenSketch", "Extension", "Runtime"];
        for n in NATIVES {
            assert!(!kept.iter().any(|k| n.package.contains(k)), "{}", n.package);
            assert!(!n.lost.is_empty() && n.ours.is_none_or(|id| items().any(|i| i.id == id)), "{}", n.package);
            assert_eq!(NATIVES.iter().filter(|o| o.package == n.package).count(), 1);
        }
    }
}
