//! Capas: baixadas em segundo plano e guardadas na memória enquanto o app está aberto.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use gpui::{Image, ImageFormat};

use crate::api::Api;

/// Quantas capas ficam na memória; as mais antigas saem primeiro.
const KEEP: usize = 600;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);

enum Cover {
    Loading,
    Ready(Arc<Image>),
    Missing,
}

#[derive(Default)]
pub struct Covers {
    known: HashMap<String, Cover>,
    order: VecDeque<String>,
}

impl Covers {
    pub fn get(&self, url: &str) -> Option<Arc<Image>> {
        match self.known.get(url) {
            Some(Cover::Ready(image)) => Some(image.clone()),
            _ => None,
        }
    }

    /// `true` uma única vez por endereço: quem recebe deve baixar.
    pub fn claim(&mut self, url: &str) -> bool {
        if self.known.contains_key(url) {
            return false;
        }
        self.known.insert(url.to_owned(), Cover::Loading);
        self.order.push_back(url.to_owned());
        true
    }

    /// Guarda o resultado e devolve as capas que saíram da memória.
    pub fn finish(&mut self, url: &str, image: Option<Arc<Image>>) -> Vec<Arc<Image>> {
        self.known.insert(url.to_owned(), image.map_or(Cover::Missing, Cover::Ready));
        let mut dropped = Vec::new();
        while self.order.len() > KEEP {
            if let Some(old) = self.order.pop_front()
                && let Some(Cover::Ready(image)) = self.known.remove(&old)
            {
                dropped.push(image);
            }
        }
        dropped
    }
}

/// O TMDB oferece a mesma capa em vários tamanhos; a lista não precisa do original.
pub fn sized(url: &str, large: bool) -> String {
    let Some((host, rest)) = url.split_once("/t/p/") else { return url.to_owned() };
    match rest.split_once('/') {
        Some((_, file)) => format!("{host}/t/p/{}/{file}", if large { "w500" } else { "w185" }),
        None => url.to_owned(),
    }
}

fn kind(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some(ImageFormat::JPEG),
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::PNG),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(ImageFormat::WEBP),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::GIF),
        _ => None,
    }
}

pub async fn fetch(api: Api, url: String) -> Option<Arc<Image>> {
    if !url.starts_with("https://") {
        return None;
    }
    let mut response = api.http().get(&url).timeout(TIMEOUT).send().await.ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(Arc::new(Image::from_bytes(kind(&bytes)?, bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmdb_covers_are_asked_in_the_size_shown() {
        let url = "https://image.tmdb.org/t/p/original/abc.jpg";
        assert_eq!(sized(url, false), "https://image.tmdb.org/t/p/w185/abc.jpg");
        assert_eq!(sized("https://covers.openlibrary.org/b/id/1-L.jpg", true), "https://covers.openlibrary.org/b/id/1-L.jpg");
    }

    #[test]
    fn a_cover_is_fetched_once_and_old_ones_leave() {
        let mut covers = Covers::default();
        assert!(covers.claim("a"));
        assert!(!covers.claim("a"));
        let image = Arc::new(Image::from_bytes(ImageFormat::PNG, vec![1]));
        covers.finish("a", Some(image));
        assert!(covers.get("a").is_some());
        for i in 0..KEEP {
            covers.claim(&i.to_string());
        }
        assert_eq!(covers.finish("0", None).len(), 1);
        assert!(covers.get("a").is_none());
    }

    #[test]
    fn only_pictures_are_accepted() {
        assert_eq!(kind(b"<html>"), None);
        assert_eq!(kind(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(ImageFormat::JPEG));
    }
}
