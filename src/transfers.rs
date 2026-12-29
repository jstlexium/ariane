//! Les travaux en cours : chacun sur son fil, les grosses copies l'une après l'autre.

use std::collections::VecDeque;
use std::path::{Component, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use ariane_core::entree::human_size;
use ariane_core::ops::{self, Control, Job, Report};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::reglages::Settings;
use crate::theme::palette;
use crate::views::icon_button;

/// Un travail plus court que ça ne s'affiche pas.
const DISCREET: Duration = Duration::from_millis(400);

pub struct Finished {
    pub job: Job,
    /// Nœud du fil que ce travail défait ou rétablit.
    pub knot: Option<u64>,
    pub report: Report,
}

struct Running {
    id: usize,
    label: String,
    undoing: bool,
    heavy: bool,
    /// WinRAR travaille seul : on peut l'arrêter, pas le suspendre.
    pausable: bool,
    control: Arc<Control>,
    started: Instant,
    /// Octets par seconde, lissés, et la dernière mesure.
    pace: f64,
    last: (Instant, u64),
}

#[derive(Default)]
pub struct Transfers {
    running: Vec<Running>,
    waiting: VecDeque<(Job, Option<u64>)>,
    next: usize,
}

impl EventEmitter<Finished> for Transfers {}

/// Ce travail copie-t-il des octets ? Un déplacement sur le même disque est immédiat.
fn heavy(job: &Job) -> bool {
    let disk = |path: &PathBuf| path.components().next().map(|c: Component| c.as_os_str().to_ascii_lowercase());
    match job {
        Job::Copy { .. } => true,
        Job::Move { sources, dest, .. } => sources.iter().any(|source| disk(source) != disk(dest)),
        _ => false,
    }
}

impl Transfers {
    pub fn add(&mut self, job: Job, knot: Option<u64>, cx: &mut Context<Self>) {
        if heavy(&job) && self.running.iter().any(|running| running.heavy) {
            self.waiting.push_back((job, knot));
        } else {
            self.start(job, knot, cx);
        }
        cx.notify();
    }

    pub fn busy(&self) -> bool {
        !self.running.is_empty()
    }

    pub fn undoing(&self) -> bool {
        self.running.iter().any(|running| running.undoing)
    }

    pub fn stop_all(&mut self) {
        self.waiting.clear();
        self.running.iter().for_each(|running| running.control.stop.stop());
    }

    fn start(&mut self, job: Job, knot: Option<u64>, cx: &mut Context<Self>) {
        let (id, control, now) = (self.next, Arc::new(Control::default()), Instant::now());
        self.next += 1;
        let running = Running {
            id,
            label: job.label(),
            undoing: knot.is_some(),
            heavy: heavy(&job),
            pausable: !matches!(job, Job::Extract(_) | Job::Unpack(_) | Job::Zip { .. }),
            control: control.clone(),
            started: now,
            pace: 0.,
            last: (now, 0),
        };
        self.running.push(running);
        let verify = Settings::get(cx).verify;
        let (send, receive) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let report = ops::run(&job, verify, &control);
            let _ = send.send_blocking(Finished { job, knot, report });
        });
        cx.spawn(async move |this, cx| {
            loop {
                let done = receive.try_recv().ok();
                let over = done.is_some();
                let alive = this.update(cx, |this, cx| match done {
                    Some(finished) => this.finish(id, finished, cx),
                    None => this.pace(id, cx),
                });
                if over || alive.is_err() {
                    return;
                }
                // Court au début : renommer ou créer doit paraître instantané.
                let wait = if this.read_with(cx, |this, _| this.is_young(id)).unwrap_or(false) { 15 } else { 200 };
                cx.background_executor().timer(Duration::from_millis(wait)).await;
            }
        })
        .detach();
    }

    fn is_young(&self, id: usize) -> bool {
        self.running.iter().any(|running| running.id == id && running.started.elapsed() < DISCREET)
    }

    fn pace(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(running) = self.running.iter_mut().find(|running| running.id == id) else { return };
        let (since, before) = running.last;
        let (elapsed, done) = (since.elapsed().as_secs_f64(), running.control.done.load(Relaxed));
        if elapsed < 0.4 {
            return;
        }
        let now = done.saturating_sub(before) as f64 / elapsed;
        running.pace = if running.pace == 0. { now } else { running.pace * 0.8 + now * 0.2 };
        running.last = (Instant::now(), done);
        cx.notify();
    }

    fn finish(&mut self, id: usize, finished: Finished, cx: &mut Context<Self>) {
        self.running.retain(|running| running.id != id);
        if !self.running.iter().any(|running| running.heavy)
            && let Some((job, knot)) = self.waiting.pop_front()
        {
            self.start(job, knot, cx);
        }
        cx.emit(finished);
        cx.notify();
    }
}

fn human_time(seconds: f64) -> String {
    match seconds as u64 {
        s @ 0..60 => format!("{} s", s.max(1)),
        s @ 60..3600 => format!("{} min", s.div_ceil(60)),
        s => format!("{} h {:02}", s / 3600, s % 3600 / 60),
    }
}

impl Render for Transfers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let rows = self.running.iter().filter(|r| r.started.elapsed() >= DISCREET).map(|running| {
            let control = &running.control;
            let (done, total) = (control.done.load(Relaxed), control.total.load(Relaxed));
            let share = if total > 0 { (done as f32 / total as f32).min(1.) } else { 0. };
            let paused = control.paused.load(Relaxed);
            let detail = if paused {
                "En pause".to_string()
            } else if !running.heavy {
                format!("{done} sur {total}")
            } else if total == 0 {
                "Calcul du total…".into()
            } else {
                let left = if running.pace > 1. {
                    format!(", reste {}", human_time(total.saturating_sub(done) as f64 / running.pace))
                } else {
                    String::new()
                };
                let pace = human_size(running.pace as u64);
                format!("{} sur {}, {pace}/s{left}", human_size(done), human_size(total))
            };
            let current = control.current.lock().unwrap().clone();
            let (pause, stop) = (control.clone(), control.clone());
            div()
                .h(px(44.))
                .w_full()
                .px_4()
                .gap_4()
                .flex()
                .items_center()
                .child(
                    div()
                        .w(px(320.))
                        .flex_none()
                        .child(div().truncate().child(running.label.clone()))
                        .child(div().truncate().text_size(px(12.)).text_color(p.ink3).child(current)),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(6.))
                        .rounded(px(3.))
                        .bg(p.line)
                        .child(div().h_full().rounded(px(3.)).bg(p.ink2).w(relative(share))),
                )
                .child(div().w(px(250.)).flex_none().text_color(p.ink2).truncate().child(detail))
                .children(running.pausable.then(|| {
                    let (icon, name) =
                        if paused { (IconName::Play, "Reprendre") } else { (IconName::Pause, "Mettre en pause") };
                    icon_button(("pause", running.id), icon, name, paused, cx).on_click(cx.listener(
                        move |_, _, _, cx| {
                            pause.paused.fetch_xor(true, Relaxed);
                            cx.notify();
                        },
                    ))
                }))
                .child(
                    icon_button(("arret", running.id), IconName::X, "Arrêter", false, cx)
                        .on_click(move |_, _, _| stop.stop.stop()),
                )
        });
        let rows: Vec<_> = rows.collect();
        let waiting = self.waiting.len();
        div().w_full().text_size(px(13.)).text_color(p.ink).children(rows).when(waiting > 0, |strip| {
            strip.child(div().px_4().pb_2().text_size(px(12.)).text_color(p.ink3).child(match waiting {
                1 => "1 autre transfert attend son tour".to_string(),
                n => format!("{n} autres transferts attendent leur tour"),
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` apporte aussi un `test`, qui masquerait celui de Rust.
    use ariane_core::ops::Clash;
    use core::prelude::v1::test;

    #[test]
    fn moves_are_heavy_only_between_disks() {
        let job = |from: &str| Job::Move { sources: vec![from.into()], dest: r"C:\b".into(), clash: Clash::Skip };
        assert!(!heavy(&job(r"c:\a")));
        assert!(heavy(&job(r"D:\a")));
    }

    #[test]
    fn remaining_time_is_rounded_for_people() {
        assert_eq!(human_time(0.2), "1 s");
        assert_eq!(human_time(61.), "2 min");
        assert_eq!(human_time(3_725.), "1 h 02");
    }
}
