//! A small pool of decode threads fed from a list that the UI rewrites
//! whenever what it wants to see changes.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::decode::{Decoder, Image};
use crate::files::File;

pub const WM_DECODED: u32 = WM_APP + 1;

const PREVIEW_SIZE: u32 = 320;

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Job {
    pub file: File,
    pub full: bool,
}

pub struct Done {
    pub job: Job,
    pub image: Option<Image>,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<Job>,
    running: HashSet<Job>,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    window: AtomicIsize,
}

pub struct Loader {
    shared: Arc<Shared>,
    done: Receiver<Done>,
}

impl Loader {
    pub fn new(max_size: u32) -> Self {
        let shared = Arc::new(Shared::default());
        let (tx, done) = channel();
        // Every core, at low priority so the desktop stays responsive.
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        for _ in 0..cores.clamp(2, 8) {
            let (shared, tx) = (shared.clone(), tx.clone());
            std::thread::spawn(move || work(&shared, &tx, max_size));
        }
        Self { shared, done }
    }

    pub fn attach(&self, window: HWND) {
        self.shared
            .window
            .store(window.0 as isize, Ordering::SeqCst);
    }

    /// Replaces everything not yet started. The first job runs first.
    pub fn request(&self, jobs: Vec<Job>) {
        let mut queue = self.shared.queue.lock().unwrap();
        let Queue { waiting, running } = &mut *queue;
        waiting.clear();
        waiting.extend(jobs.into_iter().filter(|j| !running.contains(j)));
        self.shared.ready.notify_all();
    }

    /// Blocks for the next result, for use before the window is interactive.
    pub fn wait(&self, limit: Duration) -> Option<Done> {
        self.settle(self.done.recv_timeout(limit).ok()?)
    }

    pub fn finished(&self) -> Option<Done> {
        self.settle(self.done.try_recv().ok()?)
    }

    fn settle(&self, done: Done) -> Option<Done> {
        self.shared.queue.lock().unwrap().running.remove(&done.job);
        Some(done)
    }
}

fn work(shared: &Shared, tx: &Sender<Done>, max_size: u32) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    let Ok(decoder) = Decoder::new() else { return };
    loop {
        let job = {
            let mut queue = shared.queue.lock().unwrap();
            loop {
                if let Some(job) = queue.waiting.pop_front() {
                    queue.running.insert(job.clone());
                    break job;
                }
                queue = shared.ready.wait(queue).unwrap();
            }
        };
        let image = if job.full {
            decoder.full(&job.file, max_size)
        } else {
            decoder.preview(&job.file, PREVIEW_SIZE)
        };
        if tx
            .send(Done {
                job,
                image: image.ok(),
            })
            .is_err()
        {
            return;
        }
        let window = shared.window.load(Ordering::SeqCst);
        if window != 0 {
            let window = HWND(window as _);
            let _ = unsafe { PostMessageW(Some(window), WM_DECODED, WPARAM(0), LPARAM(0)) };
        }
    }
}
