//! What the requests module sees of the real library: titles that are downloading, and titles
//! that were already there without being monitored.

use std::sync::Arc;

use reelix_api_types::library::MovieEdit;
use reelix_api_types::requests::AvailabilityStatus;
use reelix_core::MediaKind;
use reelix_core::bus::EventBus;
use reelix_db::Db;
use reelix_library::LibraryService;
use reelix_metadata::{ListenBrainz, MusicBrainz, OpenLibrary};
use reelix_requests::gateway::{AddMovieRequest, AddSeriesRequest, LibraryGateway};
use reelix_server::adapters::LibraryAdapter;

async fn sql(db: &Db, text: &str) {
    sqlx::raw_sql(sqlx::AssertSqlSafe(text.to_owned())).execute(db.pool()).await.unwrap();
}

/// One movie and one series with two seasons, both unmonitored; no network is used.
async fn setup() -> (Db, LibraryAdapter) {
    let db = Db::in_memory().await.unwrap();
    let events = EventBus::default();
    let http = reqwest::Client::new();
    let open_library = OpenLibrary::new(http.clone(), Default::default());
    let music = Arc::new(MusicBrainz::new(http.clone(), Default::default()));
    let meta = Arc::new(reelix_metadata::Tmdb::new(http.clone(), reelix_metadata::TmdbAuth::ApiKey("test".into()), Default::default()));
    let library = Arc::new(LibraryService::new(db.clone(), events.clone(), meta));
    let adapter = LibraryAdapter {
        library: library.clone(),
        db: db.clone(),
        books: Arc::new(reelix_books::BooksService::new(reelix_books::BooksDeps {
            db: db.clone(),
            events: events.clone(),
            http: http.clone(),
            library: library.clone(),
            metadata: Arc::new(open_library.clone()),
        })),
        music: Arc::new(reelix_music::MusicService::new(reelix_music::MusicDeps {
            db: db.clone(),
            events: events.clone(),
            http: http.clone(),
            library: library.clone(),
            metadata: music,
        })),
        open_library,
        listenbrainz: ListenBrainz::new(http.clone(), Default::default()),
        radio: Arc::new(reelix_radio::RadioService::new(reelix_radio::RadioDeps {
            db: db.clone(),
            events,
            http,
            providers: Default::default(),
            library_sync: None,
        })),
    };
    sql(
        &db,
        "INSERT INTO root_folders (id, path, media_kind, created_at, updated_at)
             VALUES (1, 'x:/m', 'movie', 0, 0), (2, 'x:/s', 'series', 0, 0);
         INSERT INTO movies (id, tmdb_id, title, sort_title, clean_title, year, status, monitored, quality_profile_id,
             root_folder_id, path, created_at, updated_at)
             VALUES (7, 603, 'The Matrix', 'matrix', 'thematrix', 1999, 'released', 0, 1, 1, 'x:/m/matrix', 0, 0);
         INSERT INTO series (id, tmdb_id, title, sort_title, clean_title, year, monitored, quality_profile_id,
             root_folder_id, path, created_at, updated_at)
             VALUES (9, 1399, 'The Show', 'show', 'theshow', 2011, 0, 1, 2, 'x:/s/show', 0, 0);
         INSERT INTO seasons (series_id, season_number, monitored) VALUES (9, 1, 0), (9, 2, 0);
         INSERT INTO episodes (id, series_id, season_number, episode_number, title, air_date, monitored, created_at, updated_at)
             VALUES (91, 9, 1, 1, 'a', '2011-01-01', 0, 0, 0), (92, 9, 2, 1, 'b', '2012-01-01', 0, 0, 0);",
    )
    .await;
    (db, adapter)
}

async fn download(db: &Db, columns: &str, values: &str, state: &str) {
    sql(
        db,
        &format!(
            "INSERT INTO tracked_downloads (download_client_id, download_id, protocol, title, state, added, updated, {columns})
             VALUES (1, '{columns}{state}', 'torrent', 't', '{state}', 0, 0, {values})"
        ),
    )
    .await;
}

#[tokio::test]
async fn an_approved_movie_that_was_unmonitored_is_searched_and_followed() {
    let (db, lib) = setup().await;
    let req = AddMovieRequest {
        tmdb_id: 603,
        title: "The Matrix".into(),
        year: Some(1999),
        quality_profile_id: None,
        root_folder_id: None,
        tags: vec![],
        minimum_availability: "released".into(),
        is_4k: false,
        request_id: 1,
    };
    assert_eq!(lib.add_movie(req).await.unwrap(), 7);
    assert!(lib.library.get_movie(7).await.unwrap().monitored, "nothing is grabbed for an unmonitored movie");

    let status = async || lib.availability(MediaKind::Movie, &[603]).await.unwrap()[&603].status;
    assert_eq!(status().await, AvailabilityStatus::Monitored);
    download(&db, "movie_id", "7", "failed").await;
    assert_eq!(status().await, AvailabilityStatus::Monitored, "a failed download is not in progress");
    download(&db, "movie_id", "7", "downloading").await;
    assert_eq!(status().await, AvailabilityStatus::Processing);

    // An unmonitored title stays requestable, whatever is downloading.
    let off = MovieEdit { monitored: Some(false), ..Default::default() };
    lib.library.update_movie(7, off).await.unwrap();
    assert_eq!(status().await, AvailabilityStatus::Unknown);
}

#[tokio::test]
async fn only_the_season_that_is_downloading_is_processing() {
    let (db, lib) = setup().await;
    let req = AddSeriesRequest {
        tmdb_id: 1399,
        tvdb_id: None,
        title: "The Show".into(),
        year: Some(2011),
        quality_profile_id: None,
        root_folder_id: None,
        tags: vec![],
        seasons: vec![1, 2],
        season_folder: true,
        series_type: "standard".into(),
        is_4k: false,
        request_id: 1,
    };
    assert_eq!(lib.add_series(req).await.unwrap(), 9);
    assert!(lib.library.get_series(9).await.unwrap().monitored);
    download(&db, "series_id, episode_ids", "9, '[92]'", "downloading").await;
    let a = &lib.availability(MediaKind::Series, &[1399]).await.unwrap()[&1399];
    assert_eq!(a.seasons[&1], AvailabilityStatus::Monitored);
    assert_eq!(a.seasons[&2], AvailabilityStatus::Processing);
    assert_eq!(a.status, AvailabilityStatus::Processing);
}
