//! Miniatures et icônes demandées par l'affichage, préparées sur des fils à part.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

use ariane_core::entree::{Entry, Kind};
use ariane_core::win;
use gpui_kit::*;
use smallvec::smallvec;

const WORKERS: usize = 3;
const MAX_BYTES: usize = 192 << 20;

pub const ICON: i32 = 48;
pub const TILE: i32 = 256;
pub const LARGE: i32 = 1024;

type Key = (PathBuf, i32, Option<SystemTime>);

struct Queue {
    waiting: Mutex<Vec<Key>>,
    wake: Condvar,
}

pub struct Images {
    /// `None` tant que l'image se prépare, ou s'il n'y en a pas.
    known: HashMap<Key, Option<Arc<RenderImage>>>,
    order: VecDeque<(Key, usize)>,
    bytes: usize,
    queue: Arc<Queue>,
}

impl Global for Images {}

pub fn init(cx: &mut App) {
    let queue = Arc::new(Queue { waiting: Mutex::default(), wake: Condvar::new() });
    let (send, receive) = async_channel::unbounded::<(Key, win::Picture)>();
    for _ in 0..WORKERS {
        let (queue, send) = (queue.clone(), send.clone());
        std::thread::spawn(move || {
            win::init_pictures();
            loop {
                let key = {
                    let mut waiting = queue.waiting.lock().unwrap();
                    loop {
                        // La dernière demandée d'abord : c'est celle qui est à l'écran.
                        match waiting.pop() {
                            Some(key) => break key,
                            None => waiting = queue.wake.wait(waiting).unwrap(),
                        }
                    }
                };
                if let Some(picture) = win::picture(&key.0, key.1, key.1 == ICON)
                    && send.send_blocking((key, picture)).is_err()
                {
                    return;
                }
            }
        });
    }
    cx.set_global(Images { known: HashMap::new(), order: VecDeque::new(), bytes: 0, queue });
    cx.spawn(async move |cx| {
        while let Ok(first) = receive.recv().await {
            let mut batch = vec![first];
            while let Ok(next) = receive.try_recv() {
                batch.push(next);
            }
            cx.update(|cx| {
                for (key, picture) in batch {
                    store(key, picture, cx);
                }
                cx.refresh_windows();
            });
        }
    })
    .detach();
}

fn store(key: Key, picture: win::Picture, cx: &mut App) {
    let size = picture.bgra.len();
    let Some(buffer) = image::RgbaImage::from_raw(picture.width, picture.height, picture.bgra) else { return };
    let image = Arc::new(RenderImage::new(smallvec![image::Frame::new(buffer)]));
    let mut dropped = Vec::new();
    let images = cx.global_mut::<Images>();
    images.known.insert(key.clone(), Some(image));
    images.order.push_back((key, size));
    images.bytes += size;
    while images.bytes > MAX_BYTES && images.order.len() > 1 {
        let (key, size) = images.order.pop_front().unwrap();
        images.bytes -= size;
        dropped.extend(images.known.remove(&key).flatten());
    }
    for image in dropped {
        cx.drop_image(image, None);
    }
}

/// Ce fichier a-t-il mieux à montrer que l'icône de sa nature ?
pub fn has_picture(entry: &Entry) -> bool {
    // Un fichier en ligne serait téléchargé pour en tirer une miniature.
    !entry.cloud
        && match entry.kind {
            Kind::Image | Kind::Video | Kind::App => true,
            Kind::Document => entry.extension().eq_ignore_ascii_case("pdf"),
            _ => false,
        }
}

/// Image prête, sinon `None` et elle est mise en préparation.
pub fn get(entry: &Entry, size: i32, cx: &mut App) -> Option<Arc<RenderImage>> {
    if !has_picture(entry) {
        return None;
    }
    // Une application n'a pas de miniature, seulement une icône.
    let size = if entry.kind == Kind::App { ICON } else { size };
    let key = (entry.path.clone(), size, entry.modified);
    let images = cx.global_mut::<Images>();
    if let Some(known) = images.known.get(&key) {
        return known.clone();
    }
    images.known.insert(key.clone(), None);
    images.queue.waiting.lock().unwrap().push(key);
    images.queue.wake.notify_one();
    None
}
