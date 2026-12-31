# Aversum Suite

[English](README.md)

O Aversum reúne utilitários para Windows e oito aplicativos de criação em desenvolvimento. Todos usam Rust, GPUI e o mesmo kit de interface.

![Agorel Central, onde os programas são abertos, instalados, removidos e atualizados](docs/preview/app-center.png)

**[Baixar o instalador](https://github.com/reversodoavesso/aversum-suite/releases/latest/download/Setup.exe)** para Windows 11 em x64, ou veja
[todas as versões](https://github.com/reversodoavesso/aversum-suite/releases). Você escolhe quais programas instalar e quais entram no lugar dos do
Windows, e a Agorel Central traz as versões novas quando você pedir.

> **Projeto no começo.** Os programas não têm certificado de fornecedor, e por isso o Windows dá um aviso ao abrir o instalador. O gerenciador de
> arquivos move e apaga arquivos de verdade, e o Dock esconde a barra de tarefas do Windows quando você deixa. Experimente antes com algo que possa perder.

## Os programas

| | |
|---|---|
| **Arquivos** | Abas, dois painéis, prévias, compactados como pastas, renomear em massa, desfazer, Git, uso do disco e duplicados |
| **Dock** | Aplicativos fixados e abertos, lançador, ajustes rápidos, avisos, troca de janelas, encaixe e organização opcional em mosaico |
| **Ajustes** | As configurações do PC que mudam com frequência, os programas instalados e o visual da suíte |
| **Tarefas** | O gerenciador de tarefas: o que está aberto e quanto consome, inicialização e serviços |
| **Administração** | Dispositivos, discos, eventos, registro e tarefas agendadas |
| **Terminal** | Abas e painéis para PowerShell, Prompt de Comando, Git Bash e WSL |
| **Rumo** | Navegador sobre o WebView2 da Microsoft, com cofre do Bitwarden e favoritos sincronizados com criptografia |
| **Editor de texto**, **Notas** | Texto puro em abas; notas guardadas como arquivos `.txt` |
| **Calendário**, **Relógio**, **Calculadora** | Eventos escritos em palavras comuns e calendários da web; alarmes e timers; contas e conversões como texto |
| **Imagens**, **Desenho**, **Captura** | Editar imagens, anotar capturas, gravar a tela, reconhecer texto e identificar cores |
| **Documentos** | Ler PDFs, Markdown, EPUB, arquivos do Office, planilhas, apresentações e quadrinhos |
| **Vídeo e música**, **Gravador de som**, **Câmera** | Tocar com legendas, gravar o microfone ou o PC, tirar fotos e filmar |
| **Downloads** | Busca em várias fontes de uma vez, baixa arquivos e torrents para a pasta de cada categoria e compartilha os seus; dá para assistir a um filme enquanto ele chega |
| **Enviar por perto** | Arquivos para aparelhos da mesma rede, com criptografia e sem servidor |
| **Fontes**, **Tela de bloqueio** | Ver e instalar fontes; um relógio sobre o seu papel de parede quando o PC está parado |
| **Criação** | Skendor Studio, Cromel Surface, Glifora Vector, Ondel Audio, Kadrel Motion, Plandra CAD, Tablen Codex e Ignera Muse. Veja o [escopo de cada editor](docs/brand-aversum.md). |
| **Agorel Central** | Abre, instala e remove cada um deles, e atualiza todos juntos |

O que eles têm em comum:

- **Um visual só.** Tema, cor de destaque, material, cantos, fonte e tamanho do texto são escolhidos uma vez e mudam em todos os aplicativos abertos.
- **86 línguas.** O português é o original. As outras foram feitas por um modelo de linguagem, e correções de falantes nativos são bem-vindas.
  O gerenciador de arquivos tem menos, cerca de 50.
- **Agentes, quando você permite.** Um agente de IA pode usar os aplicativos por [MCP](https://modelcontextprotocol.io). Vem desligado em cada
  aplicativo até você ligar. O que tem mais alcance ou não pode ser desfeito só acontece com o seu sim na tela, que vale para aquela vez ou, quando
  dá para desfazer, até o aplicativo fechar.
- **Sem telemetria e sem conta.** [PRIVACY.md](PRIVACY.md), em inglês, lista todas as conexões que os programas podem fazer.

## Compilar

A suíte é feita para o Windows 11 em x64; Windows 10 e ARM64 não foram testados. É preciso ter [Rust](https://rustup.rs) 1.100 ou mais novo, git, e
as Ferramentas de Build do Visual Studio com "Desenvolvimento para desktop com C++" e um SDK do Windows. `cargo xtask doctor` diz o que falta. Depois:

```
cargo build --release -p rf-app -p rf-elevate -p rf-shellguard -p apps
scripts/install-suite.ps1 -Build target\release
```

A primeira compilação demora bastante. O script copia os programas para `%LOCALAPPDATA%\Programs\Aversum` e não muda nenhuma configuração do Windows. A partir dali:

- `setup.exe` abre a Agorel Central, onde você escolhe o que abre no lugar dos aplicativos do Windows.
- `setup.exe on` faz isso com todos, e `setup.exe off` devolve o lugar ao Windows. Para links e tipos de arquivo, ele só oferece os nossos: o padrão é
  você que escolhe nas Configurações do Windows.
- "Desinstalar tudo", na Agorel Central, remove os programas e mantém os seus arquivos e ajustes.

Dez dos programas, e o servidor para agentes, também compilam e funcionam no Linux, com `cargo build --release -p apps --no-default-features`. Só foram experimentados no X11, por testes
automáticos: [docs/systems.md](docs/systems.md).

## Acervel Mídia

[reelioz/](reelioz) é uma derivação do [Reelix](https://github.com/demonzoned/Reelix) com o nosso visual: filmes, séries, livros e música numa só biblioteca. Tem
licença própria, GPL-3.0-or-later, e não faz parte do que a suíte instala: quem busca, baixa e compartilha é o Downloads. O código fica aqui para quem quiser
compilar: [reelioz/FORK_NOTES.md](reelioz/FORK_NOTES.md), em inglês.

## O que ainda falta

- Programas assinados com um certificado que o Windows conheça
- Áreas de trabalho virtuais, busca no disco inteiro, Dock em cada monitor e arrastar e soltar na área de trabalho
- Validação do shell opcional em uma sessão sem o Explorer

O [roadmap da suíte](docs/roadmap.md) reúne as frentes do shell, utilitários do Windows, Creative, agentes, Documentos, kit de desenvolvimento e distribuição.

## Leia também (em inglês)

- [CONTRIBUTING.md](CONTRIBUTING.md): como ajudar
- [AGENTS.md](AGENTS.md): as regras do código, onde fica cada coisa, como testar
- [crates/kit/README.md](crates/kit/README.md): o kit gráfico
- [docs/dev-kit.md](docs/dev-kit.md): como se faz um aplicativo e como os agentes o usam
- [docs/updates.md](docs/updates.md): como as versões novas são feitas e conferidas

## Licença e créditos

O Aversum está sob a [licença MIT](LICENSE). Ele começou como uma derivação do [rustyfiles](https://github.com/gelenmedya/rustyfiles), de Özer Güzel,
também MIT: o gerenciador de arquivos e boa parte do que conversa com o Windows vêm de lá. O Aversum é um projeto separado, e os problemas dele devem ser
relatados aqui.

A pasta `reelioz` está sob a [GPL, versão 3 ou posterior](reelioz/LICENSE), e nenhum programa da suíte é ligado a ela.

Algumas partes têm licença própria, como o motor do terminal, do [Rio](https://github.com/raphamorim/rio), código do Alacritty (Apache-2.0), as
fontes (SIL OFL 1.1) e os ícones do [Lucide](https://lucide.dev) (ISC). [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) cita cada uma; as bibliotecas em Rust estão no `Cargo.lock`.
