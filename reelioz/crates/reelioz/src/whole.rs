//! O app inteiro sem a janela: servidor embutido de verdade, numa pasta temporária.

use axum::http::Method;
use reelix_api_types::providers::{ProviderKind, ProviderSchemaDto};
use serde_json::{Value, json};

use crate::api::{Api, Transport};
use crate::form::{Answer, Field, Form, lookup};
use crate::model::{Action, Ask, Media, Page, Settings, Wanted};
use crate::{forms, pages, server};

fn untouched(form: &Form) -> Vec<Answer> {
    form.fields.iter().map(Field::answer).collect()
}

async fn send(api: &Api, form: &Form, answers: &[Answer]) -> Value {
    let (path, body) = form.request(answers).expect("formulário completo");
    api.call(form.method.clone(), &path, body.as_ref()).await.unwrap_or_else(|e| panic!("{}: {e:?}", form.path))
}

fn set(form: &Form, answers: &mut [Answer], key: &str, text: &str) {
    let at = form.fields.iter().position(|f| f.key == key).unwrap_or_else(|| panic!("campo {key}"));
    answers[at] = Answer::Text(text.into());
}

#[test]
fn the_app_works_from_an_empty_folder() {
    let dir = tempfile::tempdir().expect("pasta temporária");
    let media = dir.path().join("filmes");
    std::fs::create_dir_all(media.join("Duna (2021)")).expect("pasta de filmes");
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime");
    let embedded = server::start(dir.path().join("data"), runtime.handle().clone());
    let connect = || {
        Api::new(runtime.handle().clone(), Transport::Embedded(embedded.stage.clone()), embedded.secret_key.clone())
    };

    runtime.block_on(async {
        let api = connect();
        api.ready().await.expect("servidor pronto");

        // Sem conta, nada da biblioteca é entregue.
        let refused = pages::load(&api, &Page::Movies, "").await.expect_err("sem sessão");
        assert_eq!(refused.status, 401);
        let account = json!({"username": "teste", "password": "senha-de-teste-1"});
        api.call(Method::POST, "/setup", Some(&account)).await.expect("conta criada");

        // Entrar e guardar a sessão: um segundo cliente entra sem senha, e sair apaga isso.
        let login = json!({"username": "teste", "password": "senha-de-teste-1", "remember_me": true});
        api.call(Method::POST, "/auth/login", Some(&login)).await.expect("login");
        api.remember(true);
        let again = connect();
        again.ready().await.expect("sessão lida");
        again.get::<Value>("/auth/me").await.expect("sessão guardada");
        again.forget();
        let fresh = connect();
        fresh.ready().await.expect("sem sessão guardada");
        assert_eq!(fresh.get::<Value>("/auth/me").await.expect_err("saiu").status, 401);

        // Uma pasta raiz, pelo mesmo formulário da tela.
        let form = forms::build(&api, Ask::Folder(Media::Movie)).await.expect("formulário");
        let mut answers = untouched(&form);
        set(&form, &mut answers, "path", &media.display().to_string());
        send(&api, &form, &answers).await;

        let mut screens = vec![
            Page::Dashboard,
            Page::Movies,
            Page::Series,
            Page::Authors,
            Page::Artists,
            Page::Radio,
            Page::Collections,
            Page::Calendar,
            Page::Search,
            Page::Queue,
            Page::History,
            Page::Blocklist,
            Page::Direct,
            Page::Folders,
            Page::Profiles,
            Page::Rules,
            Page::Condition(1),
            Page::Requests,
            Page::Issues,
            Page::Users,
            Page::Tasks,
            Page::Backups,
            Page::Logs,
            Page::About,
        ];
        screens.extend(Media::ALL.map(|(m, _)| Page::Add(m)));
        for kind in [Wanted::Movies, Wanted::Episodes, Wanted::Books, Wanted::Albums] {
            screens.extend([Page::Wanted(kind, false), Page::Wanted(kind, true)]);
        }
        screens.extend(ProviderKind::ALL.iter().flat_map(|k| [Page::Providers(*k), Page::Catalog(*k)]));
        let settings: Vec<_> = Settings::ALL.into_iter().map(|(s, _)| s).filter(|s| *s != Settings::Look).collect();
        screens.extend(settings.iter().map(|s| Page::Settings(*s)));
        for screen in &screens {
            let content = pages::load(&api, screen, "").await.unwrap_or_else(|e| panic!("{screen:?}: {e:?}"));
            let blank = content.rows.is_empty() && content.cards.is_empty() && content.form.is_none();
            assert!(!blank || content.empty.is_some(), "{screen:?} não mostra nada");
        }

        // Salvar um ajuste sem mexer em nada não pode falhar nem mudar o que estava salvo.
        for which in settings {
            let form = forms::settings(&api, which).await.expect("ajustes");
            let before: Value = api.get(&form.path).await.expect("antes");
            send(&api, &form, &untouched(&form)).await;
            let after: Value = api.get(&form.path).await.expect("depois");
            // O servidor também anota aqui a última sincronização, a qualquer momento.
            for f in &form.fields {
                assert_eq!(lookup(&after, &f.key), lookup(&before, &f.key), "{which:?}: {}", f.key);
            }
        }

        // A pasta que já existia no disco aparece para importar.
        let folders = pages::load(&api, &Page::Folders, "").await.expect("pastas");
        let Some(Action::Go(import @ Page::Import(_))) = folders.rows[0].open.clone() else { panic!("sem importação") };
        let found = pages::load(&api, &import, "").await.expect("varredura");
        assert_eq!(found.rows.len(), 1);
        assert_eq!(found.rows[0].title, "Duna (2021)");

        // Todo tipo de conexão tem um formulário.
        for kind in ProviderKind::ALL {
            let schemas: Vec<ProviderSchemaDto> = api.get(&format!("/{}/schema", kind.path())).await.expect("tipos");
            let some = schemas.iter().filter(|s| s.source == "builtin").chain(schemas.iter().take(1));
            for s in some {
                let ask = Ask::Provider(kind, s.schema.implementation.clone(), None);
                let form = forms::build(&api, ask).await.expect("formulário do tipo");
                assert_eq!(form.fields.len(), form.base.as_object().map_or(0, |_| s.schema.fields.len() + 3));
            }
        }

        // Cria, edita e exclui uma regra e um mapeamento.
        let form = forms::build(&api, Ask::ReleaseRule(None)).await.expect("regra");
        let mut answers = untouched(&form);
        set(&form, &mut answers, "name", "Sem câmera");
        set(&form, &mut answers, "ignored", "cam, telesync");
        let id = send(&api, &form, &answers).await["id"].as_i64().expect("id da regra");
        let saved = forms::build(&api, Ask::ReleaseRule(Some(id))).await.expect("regra salva");
        assert_eq!(saved.base["ignored"], json!(["cam", "telesync"]));
        send(&api, &saved, &untouched(&saved)).await;

        let form = forms::build(&api, Ask::PathMapping(None)).await.expect("mapeamento");
        let mut answers = untouched(&form);
        set(&form, &mut answers, "host", "nas");
        set(&form, &mut answers, "remote_path", "/downloads");
        set(&form, &mut answers, "local_path", &media.display().to_string());
        let id = send(&api, &form, &answers).await["id"].as_i64().expect("id do mapeamento");
        let saved = forms::build(&api, Ask::PathMapping(Some(id))).await.expect("mapeamento salvo");
        send(&api, &saved, &untouched(&saved)).await;

        // Perfis, espera, agenda de backup e os outros diálogos.
        let profiles: Vec<Value> = api.get("/qualityprofiles").await.expect("perfis");
        let delays: Vec<Value> = api.get("/delayprofiles").await.expect("esperas");
        let id = |v: &Value| v["id"].as_i64().expect("id");
        for ask in [Ask::Profile(id(&profiles[0])), Ask::DelayRule(id(&delays[0])), Ask::BackupSettings] {
            let form = forms::build(&api, ask.clone()).await.unwrap_or_else(|e| panic!("{ask:?}: {e:?}"));
            send(&api, &form, &untouched(&form)).await;
        }
        for ask in [Ask::Download, Ask::Migrate, Ask::ImportFormats, Ask::QueueRemove(1)] {
            assert!(!forms::build(&api, ask).await.expect("diálogo").fields.is_empty());
        }
        let add = Ask::Add(Media::Movie, json!({"tmdb_id": 1, "tvdb_id": null, "title": "X"}));
        let form = forms::build(&api, add).await.expect("adicionar filme");
        assert!(form.body(&untouched(&form)).is_ok(), "já vem pronto para confirmar");
        let missing = forms::build(&api, Ask::Add(Media::Artist, json!({}))).await.expect_err("sem pasta de música");
        assert!(missing.message.contains("Pastas"));

        // Um formato personalizado: criar, dar uma condição de cada jeito, editar e excluir uma.
        let form = forms::build(&api, Ask::Format(None)).await.expect("formato novo");
        let mut answers = untouched(&form);
        set(&form, &mut answers, "name", "IMAX");
        let format = send(&api, &form, &answers).await["id"].as_i64().expect("id do formato");
        let condition = |kind: &str, at| Ask::Condition { format, kind: kind.into(), at };
        let form = forms::build(&api, condition("release_title", None)).await.expect("condição");
        let mut answers = untouched(&form);
        assert!(form.request(&answers).is_err(), "falta o que procurar");
        set(&form, &mut answers, "specifications.0.value", "\\bIMAX\\b");
        send(&api, &form, &answers).await;
        let form = forms::build(&api, condition("size", None)).await.expect("condição de tamanho");
        send(&api, &form, &untouched(&form)).await;
        let form = forms::build(&api, condition("release_title", Some(0))).await.expect("condição salva");
        assert_eq!(form.fields[1].value, json!("\\bIMAX\\b"));
        let mut answers = untouched(&form);
        set(&form, &mut answers, "specifications.0.name", "Tela grande");
        send(&api, &form, &answers).await;
        let shown = pages::load(&api, &Page::Format(format), "").await.expect("formato");
        let titles = |c: &crate::model::Content| c.rows.iter().map(|r| r.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&shown), ["Tela grande", "Tamanho"]);
        let Some(Action::Call(drop)) = shown.rows[1].tools.iter().find(|t| t.label == "Excluir").map(|t| t.action.clone()) else {
            panic!("sem excluir")
        };
        api.call(drop.method, &drop.path, drop.body.as_ref()).await.expect("condição excluída");
        let shown = pages::load(&api, &Page::Format(format), "").await.expect("formato");
        assert_eq!(titles(&shown), ["Tela grande"]);

        // Uma conta: criar, mudar o que pode fazer e trocar a senha.
        let form = forms::build(&api, Ask::User(None)).await.expect("conta nova");
        let mut answers = untouched(&form);
        set(&form, &mut answers, "username", "visita");
        set(&form, &mut answers, "password", "senha-de-teste-2");
        let visitor = send(&api, &form, &answers).await;
        assert_ne!(visitor["permissions"], json!(0), "começa com as permissões dos ajustes");
        let visitor = visitor["id"].as_i64().expect("id da conta");
        let form = forms::build(&api, Ask::User(Some(visitor))).await.expect("conta");
        let mut answers = untouched(&form);
        let at = form.fields.iter().position(|f| f.key == "permissions").expect("permissões");
        let Answer::Many(on) = &mut answers[at] else { panic!("permissões") };
        on.iter_mut().for_each(|on| *on = false);
        on[5] = true;
        set(&form, &mut answers, "password", "senha-de-teste-3");
        send(&api, &form, &answers).await;
        let saved: Value = api.get(&format!("/users/{visitor}")).await.expect("conta salva");
        assert_eq!(saved["permissions"], json!(reelix_api_types::Permissions::REQUEST_MOVIE.bits()));
        let users = pages::load(&api, &Page::Users, "").await.expect("contas");
        assert_eq!(users.rows.len(), 2);
        assert!(users.rows.iter().any(|r| r.badges.iter().any(|(b, _)| b == "Você")));

        // Pedidos: o formulário traz as contas e já vem pronto, com a minha escolhida.
        let wish = json!({"kind": "series", "tmdb_id": 1, "title": "X"});
        let form = forms::build(&api, Ask::Request(wish)).await.expect("pedido");
        let body = form.body(&untouched(&form)).expect("pedido pronto");
        assert_eq!((&body["tmdb_id"], &body["seasons"]), (&json!(1), &Value::Null));
        let kind = reelix_api_types::library::MediaKind::Series;
        for ask in [Ask::Decline("/requests/1".into(), "X".into()), Ask::Report(kind, 1, "X".into()), Ask::Comment(1)] {
            assert!(!forms::build(&api, ask).await.expect("diálogo").fields.is_empty());
        }

        // Importação manual: o arquivo aparece, e uma pasta de fora é recusada com a saída.
        std::fs::write(media.join("Duna (2021)").join("Duna.2021.1080p.BluRay.x264-GRP.mkv"), vec![0_u8; 4096]).expect("arquivo");
        let folder = |p: &std::path::Path| Page::Manual(format!("folder={}", crate::api::encode(&p.display().to_string())));
        let found = pages::load(&api, &folder(&media), "").await.expect("arquivos");
        assert_eq!(found.rows.len(), 1);
        assert!(found.rows[0].detail.contains("Bluray-1080p"), "{}", found.rows[0].detail);
        let Some(Action::Go(pick @ Page::Pick(..))) = found.rows[0].tools.iter().map(|t| t.action.clone()).next() else {
            panic!("sem escolha de filme")
        };
        pages::load(&api, &pick, "").await.expect("filmes");
        let outside = pages::load(&api, &folder(dir.path()), "").await.expect_err("pasta de fora");
        assert!(outside.message.contains("Pastas"));

        // Um backup criado aparece na lista.
        api.call(Method::POST, "/system/backups", None).await.expect("backup");
        let backups = pages::load(&api, &Page::Backups, "").await.expect("backups");
        assert_eq!(backups.rows.len(), 1);
    });
    embedded.stop();
}

/// Uma pasta de dados de exemplo, para olhar as telas cheias: conta `teste`, sessão já salva.
/// `REELIOZ_SAMPLE_DIR=<pasta vazia> cargo test -p reelioz sample -- --ignored`
#[test]
#[ignore = "cria uma pasta de exemplo para abrir com --data-dir"]
fn sample_library() {
    const FILMS: [(&str, i32, &str); 14] = [
        ("Interestelar", 2014, "gEU2QniE6E77NI6lCU6MxlNBvIx"),
        ("A Origem", 2010, "oYuLEt3zVCKq57qu2F8dT7NIa6f"),
        ("Matrix", 1999, "f89U3ADr1oiB1s9GkdPOEpXUk5H"),
        ("Clube da Luta", 1999, "pB8BM7pdSp6B6Ih7QZ4DrQ3PmJK"),
        ("Duna", 2021, "d5NXSklXo0qyIYkgV94XAgMIckC"),
        ("Cidade de Deus", 2002, ""),
        ("Central do Brasil", 1998, ""),
        ("Blade Runner 2049", 2017, "gajva2L0rPYkEWjzgFlBXCAVBE5"),
        ("Parasita", 2019, "7IiTTgloJzvGI1TAYymCfbfl3vT"),
        ("O Auto da Compadecida", 2000, ""),
        ("Ainda Estou Aqui", 2024, ""),
        ("Bacurau", 2019, ""),
        ("O Senhor dos Anéis: A Sociedade do Anel", 2001, "6oom5QYQ2yQTMJIbnvbkBL9cHo6"),
        ("Oppenheimer", 2023, "8Gxv8gSFCU0XGDykEGv7zR1n2ua"),
    ];
    let dir = std::path::PathBuf::from(std::env::var_os("REELIOZ_SAMPLE_DIR").expect("REELIOZ_SAMPLE_DIR"));
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("runtime");
    let embedded = server::start(dir.clone(), runtime.handle().clone());
    let api =
        Api::new(runtime.handle().clone(), Transport::Embedded(embedded.stage.clone()), embedded.secret_key.clone());
    runtime.block_on(async {
        api.ready().await.expect("servidor pronto");
        let account = json!({"username": "teste", "password": "senha-de-teste-1"});
        api.call(Method::POST, "/setup", Some(&account)).await.expect("conta");
        let login = json!({"username": "teste", "password": "senha-de-teste-1", "remember_me": true});
        api.call(Method::POST, "/auth/login", Some(&login)).await.expect("login");
        api.remember(true);
        let media = dir.join("midia");
        std::fs::create_dir_all(media.join("filmes").join("Tropa de Elite (2007)")).expect("pasta");
        std::fs::create_dir_all(media.join("series")).expect("pasta");
        for kind in ["filmes", "series"] {
            let of = if kind == "filmes" { "movie" } else { "series" };
            let body = json!({"path": media.join(kind), "media_kind": of});
            api.call(Method::POST, "/rootfolders", Some(&body)).await.expect("pasta raiz");
        }
        let url = format!("sqlite://{}", dir.join("reelix.db").display().to_string().replace('\\', "/"));
        let pool = sqlx::SqlitePool::connect(&url).await.expect("banco");
        let now = chrono::Utc::now().timestamp_millis();
        for (i, (title, year, poster)) in FILMS.iter().enumerate() {
            let images = if poster.is_empty() {
                json!({})
            } else {
                json!({"poster": format!("https://image.tmdb.org/t/p/original/{poster}.jpg")})
            };
            sqlx::query(
                "INSERT INTO movies (tmdb_id, title, sort_title, clean_title, year, status, overview, runtime, studio,
                 genres, images, monitored, quality_profile_id, root_folder_id, path, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, 'released', ?, 142, 'Estúdio', '[\"Drama\",\"Ficção\"]', ?, ?, 1, 1, ?, ?, ?)",
            )
            .bind(i as i64 + 1)
            .bind(title)
            .bind(title.to_lowercase())
            .bind(title.to_lowercase())
            .bind(year)
            .bind("Uma sinopse de exemplo, longa o bastante para ocupar mais de uma linha na tela do filme. ".repeat(3))
            .bind(images.to_string())
            .bind(i % 4 != 3)
            .bind(media.join("filmes").join(title).display().to_string())
            .bind(now)
            .bind(now)
            .execute(&pool)
            .await
            .expect("filme");
        }
        sqlx::query(
            "INSERT INTO series (tmdb_id, title, sort_title, clean_title, year, network, images, quality_profile_id,
             root_folder_id, path, created_at, updated_at)
             VALUES (1396, 'Breaking Bad', 'breaking bad', 'breakingbad', 2008, 'AMC', ?, 1, 2, ?, ?, ?)",
        )
        .bind(json!({"poster": "https://image.tmdb.org/t/p/original/ztkUQFLlC19CCMYHW9o1zWhJRNq.jpg"}).to_string())
        .bind(media.join("series").join("Breaking Bad").display().to_string())
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .expect("série");
        let today = chrono::Local::now().date_naive();
        for season in 1..=3_i64 {
            sqlx::query("INSERT INTO seasons (series_id, season_number) VALUES (1, ?)")
                .bind(season)
                .execute(&pool)
                .await
                .expect("temporada");
            for episode in 1..=8_i64 {
                let day = today + chrono::Duration::days((season - 3) * 60 + episode * 3 - 12);
                sqlx::query(
                    "INSERT INTO episodes (series_id, season_number, episode_number, title, air_date, created_at, updated_at)
                     VALUES (1, ?, ?, ?, ?, ?, ?)",
                )
                .bind(season)
                .bind(episode)
                .bind(format!("Episódio de exemplo {episode}"))
                .bind(day.to_string())
                .bind(now)
                .bind(now)
                .execute(&pool)
                .await
                .expect("episódio");
            }
        }
        for (i, event) in ["grabbed", "imported", "download_failed", "renamed", "file_deleted"].iter().enumerate() {
            sqlx::query("INSERT INTO history (event_type, movie_id, source_title, indexer, date) VALUES (?, ?, ?, 'Exemplo', ?)")
                .bind(event)
                .bind(i as i64 + 1)
                .bind(format!("{}.{}.1080p.BluRay.x264-EXEMPLO", FILMS[i].0.replace(' ', "."), FILMS[i].1))
                .bind(now - i as i64 * 3_600_000)
                .execute(&pool)
                .await
                .expect("histórico");
        }
        let visitor = json!({"username": "marina", "display_name": "Marina", "password": "senha-de-teste-2"});
        api.call(Method::POST, "/users", Some(&visitor)).await.expect("outra conta");
        let wishes = [("pending", None), ("pending", None), ("processing", None), ("available", None), ("declined", Some("Já temos a versão estendida."))];
        for (i, (status, reason)) in wishes.iter().enumerate() {
            let (title, year, poster) = FILMS[i + 7];
            sqlx::query(
                "INSERT INTO requests (user_id, media_kind, tmdb_id, title, year, poster, status, decline_reason, created_at, updated_at)
                 VALUES (2, 'movie', ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(i as i64 + 8)
            .bind(title)
            .bind(year)
            .bind((!poster.is_empty()).then(|| format!("https://image.tmdb.org/t/p/original/{poster}.jpg")))
            .bind(status)
            .bind(reason)
            .bind(now - i as i64 * 7_200_000)
            .bind(now)
            .execute(&pool)
            .await
            .expect("pedido");
        }
        for (i, (kind, status, message)) in
            [("audio", "open", "O som fica atrasado depois de uma hora."), ("subtitles", "resolved", "A legenda é de outra versão.")].iter().enumerate()
        {
            sqlx::query(
                "INSERT INTO issues (user_id, media_kind, tmdb_id, title, year, issue_type, status, message, created_at, updated_at)
                 VALUES (2, 'movie', ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(i as i64 + 1)
            .bind(FILMS[i].0)
            .bind(FILMS[i].1)
            .bind(kind)
            .bind(status)
            .bind(message)
            .bind(now)
            .bind(now)
            .execute(&pool)
            .await
            .expect("problema");
        }
        let format = json!({"name": "IMAX", "include_in_rename": true, "specifications": [
            {"name": "IMAX no nome", "type": "release_title", "value": "\\bIMAX\\b", "required": true},
            {"name": "Sem câmera", "type": "source", "value": "cam", "negate": true},
            {"name": "Tamanho", "type": "size", "min_gb": 5, "max_gb": 40},
        ]});
        api.call(Method::POST, "/customformats", Some(&format)).await.expect("formato");
        for name in ["Tropa.de.Elite.2007.1080p.BluRay.x264-EXEMPLO.mkv", "Matrix.1999.2160p.WEB-DL.x265-EXEMPLO.mkv"] {
            std::fs::write(media.join("filmes").join("Tropa de Elite (2007)").join(name), vec![0_u8; 200_000]).expect("vídeo");
        }
        pool.close().await;
        for page in [Page::Requests, Page::Issues, Page::Issue(1), Page::Users, Page::Format(1)] {
            let content = pages::load(&api, &page, "").await.unwrap_or_else(|e| panic!("{page:?}: {e:?}"));
            assert!(content.head.is_some() || !content.rows.is_empty(), "{page:?}");
        }
        for page in [Page::Movies, Page::Movie(1), Page::Series, Page::Show(1), Page::Season(1, 3), Page::Calendar, Page::History] {
            let content = pages::load(&api, &page, "").await.unwrap_or_else(|e| panic!("{page:?}: {e:?}"));
            assert!(!content.rows.is_empty(), "{page:?}");
        }
    });
    embedded.stop();
}
