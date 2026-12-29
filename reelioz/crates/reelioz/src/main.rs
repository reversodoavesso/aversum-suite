//! Acervel: app nativo em Rust, desenhado com o Aversum Kit (GPUI sobre Direct3D 11).
//!
//! Um único executável: a janela, os ícones e o servidor Reelix estão nele. Não há navegador,
//! WebView, página HTML nem porta de rede; a janela chama o servidor na memória.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod custom;
mod form;
mod forms;
mod format;
mod images;
mod manual;
mod model;
mod pages;
mod people;
mod server;
mod session;
mod view;
#[cfg(test)]
mod whole;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use gpui::{AppContext, px, size};

use api::{Api, Transport};

#[derive(Debug, Default, PartialEq)]
struct Args {
    data_dir: Option<PathBuf>,
    server_url: Option<String>,
}

fn parse(args: impl IntoIterator<Item = String>) -> Args {
    let mut out = Args::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => out.data_dir = args.next().map(PathBuf::from),
            "--server-url" => out.server_url = args.next().map(|u| u.trim_end_matches('/').to_owned()),
            _ => {}
        }
    }
    out
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // O yt-dlp chama este mesmo executável como motor JavaScript: responde e sai, sem janela.
    if let Some(code) = reelix_direct::js::answer(&args) {
        return code;
    }
    if let Ok(program) = std::env::current_exe() {
        reelix_direct::js::offer(program);
    }
    let args = parse(args);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("reelix")
        .build()
        .expect("runtime assíncrono");

    let (embedded, transport, key) = match args.server_url {
        Some(url) => (None, Transport::Remote(url), None),
        None => {
            let dir = args.data_dir.unwrap_or_else(server::default_data_dir);
            let embedded = server::start(dir, runtime.handle().clone());
            let (stage, key) = (embedded.stage.clone(), embedded.secret_key.clone());
            (Some(embedded), Transport::Embedded(stage), key)
        }
    };
    let api = Api::new(runtime.handle().clone(), transport, key);

    kit::run(move |cx| {
        kit::open("Acervel Mídia", size(px(1240.), px(820.)), cx, |window, cx| {
            cx.new(|cx| view::App::new(api, window, cx))
        })
        .expect("a janela abre");
    });

    if let Some(embedded) = embedded {
        embedded.stop();
    }
    runtime.shutdown_timeout(Duration::from_secs(2));
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_optional_and_a_missing_value_is_ignored() {
        let args = |a: &[&str]| parse(a.iter().map(|s| (*s).to_owned()));
        assert_eq!(args(&[]), Args::default());
        assert_eq!(args(&["--data-dir"]), Args::default());
        let both = args(&["--server-url", "http://pc:7700/", "--data-dir", "D:\\r"]);
        assert_eq!(both.server_url.as_deref(), Some("http://pc:7700"));
        assert_eq!(both.data_dir, Some(PathBuf::from("D:\\r")));
    }
}
