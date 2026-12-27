//! The two threads behind an open document: one draws its pages, the other reads what they say.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

use apps::pdf_text::{Document, Heading, Link};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use rf_win::{
    look::pdf::{Pdf, PdfError},
    ocr::{self, Text},
    thumbs::Bgra,
};

/// Pages whose size is read between two pictures: a long file opens without reading them all.
const SIZES: usize = 64;
/// How wide a page that is a picture is drawn to read its letters.
const READ_WIDTH: u32 = 1800;
/// Points in a unit of Windows' sizes, 1/96 inch.
pub const POINT: f32 = 0.75;

pub enum Said {
    /// The size of the first page for all of them: the others follow.
    Opened(Vec<(f32, f32)>),
    /// It wants a password, or another one.
    Locked,
    Failed(String),
    Sizes { from: usize, sizes: Vec<(f32, f32)> },
    Drawn { page: usize, width: u32, picture: Bgra },
    About { headings: Vec<Heading>, form: bool },
    Read { page: usize, text: Text, links: Vec<Link> },
}

/// Both threads end when this is dropped.
pub struct Work {
    ask: mpsc::Sender<(usize, u32)>,
    /// The page in view: it is read first.
    near: Arc<AtomicUsize>,
}

impl Work {
    pub fn start(path: PathBuf, password: Option<String>) -> (Self, UnboundedReceiver<Said>) {
        let (ask, asked) = mpsc::channel();
        let (say, said) = unbounded();
        let near = Arc::new(AtomicUsize::new(0));
        let wanted = near.clone();
        let failed = say.clone();
        let started = std::thread::Builder::new().name("pdf-pages".into()).spawn(move || draw(path, password, &asked, &say, wanted));
        if let Err(e) = started {
            let _ = failed.unbounded_send(Said::Failed(e.to_string()));
        }
        (Self { ask, near }, said)
    }

    pub fn draw(&self, page: usize, width: u32) {
        let _ = self.ask.send((page, width));
    }

    pub fn near(&self, page: usize) {
        self.near.store(page, Ordering::Relaxed);
    }
}

fn draw(path: PathBuf, password: Option<String>, asked: &mpsc::Receiver<(usize, u32)>, say: &UnboundedSender<Said>, near: Arc<AtomicUsize>) {
    let pdf = match Pdf::open(&path, password.as_deref()) {
        Ok(pdf) => pdf,
        Err(e) => {
            let locked = e.downcast_ref::<PdfError>() == Some(&PdfError::Password);
            let gone = !path.is_file();
            let _ = say.unbounded_send(if locked {
                Said::Locked
            } else {
                Said::Failed(if gone { t!("O arquivo não está mais aqui.") } else { t!("Ele está danificado ou não é um PDF.") }.into())
            });
            return;
        }
    };
    let count = pdf.page_count() as usize;
    let a4 = (794., 1123.);
    let first = pdf.page_size(0).unwrap_or(a4);
    if say.unbounded_send(Said::Opened(vec![first; count])).is_err() {
        return;
    }
    let to_read = say.clone();
    let reader = std::thread::Builder::new().name("pdf-text".into()).spawn(move || read(&path, password.as_deref(), count, &to_read, &near));
    if let Err(e) = reader {
        eprintln!("the text is not read: {e}");
    }
    let mut sized = 1;
    loop {
        let one = if sized < count {
            match asked.try_recv() {
                Ok(one) => one,
                Err(mpsc::TryRecvError::Disconnected) => return,
                Err(mpsc::TryRecvError::Empty) => {
                    let to = (sized + SIZES).min(count);
                    let sizes = (sized..to).map(|i| pdf.page_size(i as u32).unwrap_or(first)).collect();
                    if say.unbounded_send(Said::Sizes { from: sized, sizes }).is_err() {
                        return;
                    }
                    sized = to;
                    continue;
                }
            }
        } else {
            let Ok(one) = asked.recv() else { return };
            one
        };
        // A fast scroll asks for many: the last ones are the ones in view.
        let mut all = vec![one];
        all.extend(asked.try_iter());
        for (page, width) in all.into_iter().rev() {
            match pdf.render(page as u32, width) {
                Ok(picture) => {
                    if say.unbounded_send(Said::Drawn { page, width, picture }).is_err() {
                        return;
                    }
                }
                Err(e) => eprintln!("page {} was not drawn: {e:#}", page + 1),
            }
        }
    }
}

fn read(path: &Path, password: Option<&str>, count: usize, say: &UnboundedSender<Said>, near: &AtomicUsize) {
    let document = Document::open(path, password).inspect_err(|e| eprintln!("no text layer: {e}")).ok();
    if let Some(d) = &document
        && say.unbounded_send(Said::About { headings: d.headings(), form: d.has_form() }).is_err()
    {
        return;
    }
    // Opened only when a page has to be read from its picture.
    let mut pictures = None;
    let mut done = vec![false; count];
    for _ in 0..count {
        let from = near.load(Ordering::Relaxed);
        let Some(page) = (0..count).map(|i| (from + i) % count).find(|p| !done[*p]) else { return };
        done[page] = true;
        let mut text = document.as_ref().map(|d| d.words(page)).unwrap_or_default();
        if text.is_empty() {
            let pdf = pictures.get_or_insert_with(|| Pdf::open(path, password).ok());
            text = pdf.as_ref().and_then(|pdf| look(pdf, page)).unwrap_or_default();
        }
        let links = document.as_ref().map(|d| d.links(page)).unwrap_or_default();
        if say.unbounded_send(Said::Read { page, text, links }).is_err() {
            return;
        }
    }
}

/// Reads a page that is a picture, with Windows' own reader.
fn look(pdf: &Pdf, page: usize) -> Option<Text> {
    let picture = pdf.render(page as u32, READ_WIDTH).ok()?;
    let (wide, _) = pdf.page_size(page as u32).ok()?;
    let k = wide * POINT / picture.width as f32;
    let mut text = ocr::recognize(&picture).ok()?;
    for w in text.lines.iter_mut().flatten() {
        (w.x, w.y, w.w, w.h) = (w.x * k, w.y * k, w.w * k, w.h * k);
    }
    Some(text)
}
