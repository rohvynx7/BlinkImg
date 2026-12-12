//! Window state: which files are open, what is on screen and how input moves
//! between them.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

use crate::decode::{Frame, Image};
use crate::files::{self, File};
use crate::gfx::{self, ACCENT, Gfx, Rect, TILE, client_size};
use crate::loader::{Done, Job, Loader};
use crate::timing::Timing;
use crate::view::{Size, View};

pub const WM_LISTED: u32 = WM_APP + 2;
pub const ANIMATION_TIMER: usize = 1;

/// Paths arriving closer together than this belong to the same selection.
const BATCH_GAP: Duration = Duration::from_millis(1500);
/// Previews kept around the current position.
const PREVIEW_REACH: usize = 200;

type Listing = (u64, Vec<File>);

struct Picture {
    bitmap: ID2D1Bitmap,
    source: (u32, u32),
    size: (u32, u32),
    orientation: u16,
    /// Empty unless the file is animated.
    frames: Vec<Frame>,
}

impl Picture {
    /// Size as the viewer should see it, after orientation.
    fn shown_size(&self) -> Size {
        let (w, h) = (self.source.0 as f32, self.source.1 as f32);
        if self.orientation >= 5 {
            (h, w)
        } else {
            (w, h)
        }
    }
}

#[derive(Default)]
struct Slot {
    preview: Option<Picture>,
    full: Option<Picture>,
    broken: bool,
}

impl Slot {
    fn best(&self) -> Option<&Picture> {
        self.full.as_ref().or(self.preview.as_ref())
    }
}

pub struct App {
    window: HWND,
    gfx: Option<Gfx>,
    loader: Loader,
    files: Vec<File>,
    index: usize,
    grid: bool,
    /// The list is a selection the user opened, not the contents of a folder.
    selection: bool,
    view: View,
    scroll: f32,
    cache: HashMap<File, Slot>,
    wanted: HashSet<File>,
    last_arrival: Option<Instant>,
    listing: (Sender<Listing>, Receiver<Listing>),
    generation: u64,
    drag: Option<(f32, f32)>,
    pressed: Option<usize>,
    opened_from_grid: Option<Instant>,
    frame: usize,
    animating: bool,
    restore: Option<(isize, WINDOWPLACEMENT)>,
    drawn_size: (u32, u32),
    timing: Option<Timing>,
}

impl App {
    pub fn new(
        window: HWND,
        loader: Loader,
        timing: Option<Timing>,
    ) -> windows::core::Result<Self> {
        let mut app = Self {
            window,
            gfx: None,
            loader,
            files: Vec::new(),
            index: 0,
            grid: false,
            selection: false,
            view: View::default(),
            scroll: 0.0,
            cache: HashMap::new(),
            wanted: HashSet::new(),
            last_arrival: None,
            listing: channel(),
            generation: 0,
            drag: None,
            pressed: None,
            opened_from_grid: None,
            frame: 0,
            animating: false,
            restore: None,
            drawn_size: client_size(window),
            timing,
        };
        app.gfx = Some(Gfx::new(window, app.ui_scale())?);
        Ok(app)
    }

    fn ui_scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.window) as f32 / 96.0 }
    }

    fn window_size(&self) -> Size {
        let (w, h) = client_size(self.window);
        (w as f32, h as f32)
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    fn close(&self) {
        let _ = unsafe { PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    fn current(&self) -> Option<&File> {
        self.files.get(self.index)
    }

    fn shown(&self) -> Option<&Picture> {
        self.cache.get(self.current()?)?.best()
    }

    // ---- file list -----------------------------------------------------

    /// Takes paths from the command line, a drop, or another instance.
    pub fn open(&mut self, mut incoming: Vec<File>, may_join: bool) {
        let now = Instant::now();
        let joins = may_join && self.last_arrival.is_some_and(|t| now - t < BATCH_GAP);
        self.last_arrival = Some(now);
        if incoming.is_empty() {
            return;
        }

        let keep = self.current().cloned();
        if joins {
            if !self.selection {
                // Drop the folder listing and keep only what was opened.
                self.files = keep.iter().cloned().collect();
            }
            let have: HashSet<File> = self.files.iter().cloned().collect();
            incoming.retain(|f| !have.contains(f));
            self.files.append(&mut incoming);
        } else {
            self.files = incoming;
            self.cache.clear();
        }
        self.generation += 1;
        self.selection = self.files.len() > 1;
        self.reset_view();

        if self.selection {
            files::sort(&mut self.files);
            self.grid = true;
            self.index = keep
                .filter(|_| joins)
                .and_then(|k| self.files.iter().position(|f| *f == k))
                .unwrap_or(0);
            if !joins {
                self.scroll = 0.0;
            }
        } else {
            self.index = 0;
            self.grid = false;
            self.list_folder();
        }
        self.refresh();
    }

    fn list_folder(&self) {
        let Some(file) = self.current().cloned() else {
            return;
        };
        let (tx, generation, window) = (
            self.listing.0.clone(),
            self.generation,
            self.window.0 as isize,
        );
        std::thread::spawn(move || {
            if tx.send((generation, files::siblings(&file))).is_ok() {
                let window = HWND(window as _);
                let _ = unsafe { PostMessageW(Some(window), WM_LISTED, WPARAM(0), LPARAM(0)) };
            }
        });
    }

    pub fn folder_listed(&mut self) {
        let latest = self
            .listing
            .1
            .try_iter()
            .filter(|(g, _)| *g == self.generation)
            .last();
        let Some((_, found)) = latest else { return };
        let Some(current) = self.current() else {
            return;
        };
        // A file with an unfamiliar extension is not listed; keep it alone.
        if let Some(index) = found.iter().position(|f| f == current) {
            self.files = found;
            self.index = index;
            self.refresh();
        }
    }

    // ---- loading -------------------------------------------------------

    fn cell(&self) -> f32 {
        (190.0 * self.ui_scale()).round()
    }

    fn columns(&self) -> usize {
        ((self.window_size().0 / self.cell()) as usize).max(1)
    }

    fn visible_cells(&self) -> std::ops::Range<usize> {
        let (columns, cell) = (self.columns(), self.cell());
        let first = (self.scroll / cell) as usize * columns;
        let rows = (self.window_size().1 / cell) as usize + 2;
        first.min(self.files.len())..(first + rows * columns).min(self.files.len())
    }

    /// Indices worth having a preview for, most urgent first.
    fn preview_order(&self) -> Vec<usize> {
        let len = self.files.len();
        if len == 0 {
            return Vec::new();
        }
        let (mut order, mut before, mut after) = if self.grid {
            let visible = self.visible_cells();
            (visible.clone().collect(), visible.start, visible.end)
        } else {
            (vec![self.index], self.index, self.index + 1)
        };
        for _ in 0..PREVIEW_REACH {
            if after < len {
                order.push(after);
                after += 1;
            }
            if before > 0 {
                before -= 1;
                order.push(before);
            }
        }
        order
    }

    /// Drops what has moved out of reach and queues what is missing.
    fn request(&mut self) {
        let order = self.preview_order();
        self.wanted = order.iter().map(|&i| self.files[i].clone()).collect();
        self.cache.retain(|f, _| self.wanted.contains(f));

        // Full decodes only for the picture on screen and its two neighbours.
        let near: Vec<File> = if self.grid {
            Vec::new()
        } else {
            [
                Some(self.index),
                Some(self.index + 1),
                self.index.checked_sub(1),
            ]
            .into_iter()
            .flatten()
            .filter_map(|i| self.files.get(i).cloned())
            .collect()
        };
        for (file, slot) in &mut self.cache {
            if !near.contains(file) {
                slot.full = None;
            }
        }

        let mut jobs = Vec::new();
        let mut push = |file: &File, full: bool| {
            let missing = self
                .cache
                .get(file)
                .is_none_or(|s| !s.broken && s.full.is_none() && (full || s.preview.is_none()));
            if missing {
                jobs.push(Job {
                    file: file.clone(),
                    full,
                });
            }
        };
        if let Some((current, neighbours)) = near.split_first() {
            push(current, false);
            push(current, true);
            neighbours.iter().for_each(|f| push(f, false));
            neighbours.iter().for_each(|f| push(f, true));
        }
        for &i in &order {
            if !near.contains(&self.files[i]) {
                push(&self.files[i], false);
            }
        }
        self.loader.request(jobs);
    }

    pub fn decoded(&mut self) {
        let mut changed = false;
        while let Some(done) = self.loader.finished() {
            changed |= self.accept(done);
        }
        if changed {
            self.update_title();
            self.sync_animation();
            self.redraw();
        }
    }

    pub fn accept(&mut self, done: Done) -> bool {
        if !self.wanted.contains(&done.job.file) {
            return false;
        }
        let picture = done.image.and_then(|image| self.upload(image));
        let slot = self.cache.entry(done.job.file).or_default();
        match picture {
            Some(p) if done.job.full => slot.full = Some(p),
            Some(p) => slot.preview = Some(p),
            // A failed preview still leaves the full decode to try.
            None => slot.broken |= done.job.full || self.grid,
        }
        true
    }

    fn upload(&mut self, mut image: Image) -> Option<Picture> {
        let bitmap = self
            .gfx
            .as_mut()?
            .bitmap(image.size, &image.frames.first()?.pixels)
            .ok()?;
        if image.frames.len() == 1 {
            image.frames.clear();
        }
        Some(Picture {
            bitmap,
            source: image.source,
            size: image.size,
            orientation: image.orientation,
            frames: image.frames,
        })
    }

    fn refresh(&mut self) {
        if self.grid {
            self.reveal_selection();
        }
        self.request();
        self.update_title();
        self.sync_animation();
        self.redraw();
    }

    fn update_title(&self) {
        let title = match self.current() {
            None => "BlinkImg".to_string(),
            Some(file) => {
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                let mut title = format!("{name}  ({}/{})", self.index + 1, self.files.len());
                if let (false, Some(p)) = (self.grid, self.shown()) {
                    let size = p.shown_size();
                    let percent = self.view.scale(size, self.window_size()) * 100.0;
                    title += &format!("  {} x {}  {percent:.0}%", size.0, size.1);
                }
                title + " - BlinkImg"
            }
        };
        let title = files::wide(title);
        let _ = unsafe { SetWindowTextW(self.window, PCWSTR(title.as_ptr())) };
    }

    // ---- animation -----------------------------------------------------

    fn delay(&self) -> Option<u32> {
        let picture = self.shown().filter(|_| !self.grid)?;
        picture.frames.get(self.frame).map(|f| f.delay_ms)
    }

    fn sync_animation(&mut self) {
        match self.delay() {
            Some(delay) if !self.animating => {
                self.animating = true;
                unsafe { SetTimer(Some(self.window), ANIMATION_TIMER, delay, None) };
            }
            None if self.animating => self.stop_animation(),
            _ => {}
        }
    }

    fn stop_animation(&mut self) {
        self.animating = false;
        let _ = unsafe { KillTimer(Some(self.window), ANIMATION_TIMER) };
    }

    pub fn animate(&mut self) {
        let Some(file) = self.current().cloned() else {
            return;
        };
        let Some(picture) = self.cache.get_mut(&file).and_then(|s| s.full.as_mut()) else {
            return;
        };
        if picture.frames.is_empty() {
            return;
        }
        self.frame = (self.frame + 1) % picture.frames.len();
        let frame = &picture.frames[self.frame];
        let _ = unsafe {
            picture
                .bitmap
                .CopyFromMemory(None, frame.pixels.as_ptr().cast(), picture.size.0 * 4)
        };
        unsafe { SetTimer(Some(self.window), ANIMATION_TIMER, frame.delay_ms, None) };
        self.redraw();
    }

    // ---- painting ------------------------------------------------------

    pub fn paint(&mut self) {
        let size = client_size(self.window);
        if size != self.drawn_size {
            self.drawn_size = size;
            self.refresh();
        }
        let Some(mut gfx) = self.gfx.take() else {
            return;
        };
        let window = self.window_size();
        let whole = (0.0, 0.0, window.0, window.1);
        let kept = gfx.draw(|canvas| {
            if self.files.is_empty() {
                canvas.text(whole, "Drop images here");
            } else if self.grid {
                self.paint_grid(canvas);
            } else if let Some(p) = self.shown() {
                canvas.image(&p.bitmap, self.view.rect(p.shown_size(), window), p.orientation);
            } else if self.current().is_some_and(|f| self.is_broken(f)) {
                canvas.text(
                    whole,
                    "This file could not be opened.\nHEIC and AVIF need the codec extensions from the Microsoft Store.",
                );
            }
        });
        self.gfx = Some(gfx);
        if !kept {
            self.cache.clear();
            self.stop_animation();
            self.refresh();
        }
        self.record_timing();
    }

    fn is_broken(&self, file: &File) -> bool {
        self.cache.get(file).is_some_and(|s| s.broken)
    }

    fn grid_rect(&self, index: usize) -> Rect {
        let (columns, cell) = (self.columns(), self.cell());
        let left = ((self.window_size().0 - columns as f32 * cell) / 2.0).round();
        (
            left + (index % columns) as f32 * cell,
            (index / columns) as f32 * cell - self.scroll,
            cell,
            cell,
        )
    }

    fn paint_grid(&self, canvas: &gfx::Canvas) {
        let scale = self.ui_scale();
        let gap = (5.0 * scale).round();
        for i in self.visible_cells() {
            let (x, y, w, h) = self.grid_rect(i);
            let tile = (x + gap, y + gap, w - gap * 2.0, h - gap * 2.0);
            canvas.fill(tile, TILE);
            let file = &self.files[i];
            if let Some(p) = self.cache.get(file).and_then(Slot::best) {
                let (iw, ih) = p.shown_size();
                let fit = (tile.2 / iw).min(tile.3 / ih).min(1.0);
                let (dw, dh) = (iw * fit, ih * fit);
                let area = (
                    tile.0 + (tile.2 - dw) / 2.0,
                    tile.1 + (tile.3 - dh) / 2.0,
                    dw,
                    dh,
                );
                canvas.image(&p.bitmap, area, p.orientation);
            } else if self.is_broken(file) {
                canvas.text(tile, "Can't open");
            }
            if i == self.index {
                canvas.outline(tile, ACCENT, 2.0 * scale);
            }
        }
    }

    fn record_timing(&mut self) {
        if self.timing.is_none() || self.files.is_empty() {
            return;
        }
        let done = |file: &File, full: bool| {
            self.cache.get(file).is_some_and(|s| {
                s.broken
                    || if full {
                        s.full.is_some()
                    } else {
                        s.best().is_some()
                    }
            })
        };
        let first = self.current().is_some_and(|f| done(f, false));
        let complete = if self.grid {
            self.files.iter().all(|f| done(f, false))
        } else {
            self.current().is_some_and(|f| done(f, true))
        };
        let last = if self.grid {
            "all previews"
        } else {
            "full resolution"
        };
        let Some(timing) = &mut self.timing else {
            return;
        };
        if first {
            timing.mark("first picture");
        }
        if complete {
            timing.mark(last);
            if let Some(timing) = self.timing.take() {
                timing.finish();
                self.close();
            }
        }
    }

    // ---- navigation ----------------------------------------------------

    fn reset_view(&mut self) {
        // Rewind an animation we are leaving so it restarts cleanly.
        if self.frame != 0 {
            if let Some(file) = self.current().cloned()
                && let Some(slot) = self.cache.get_mut(&file)
            {
                slot.full = None;
            }
            self.frame = 0;
        }
        self.view = View::default();
        self.stop_animation();
    }

    fn go(&mut self, index: isize) {
        let index = index.clamp(0, self.files.len().saturating_sub(1) as isize) as usize;
        if index != self.index {
            self.reset_view();
            self.index = index;
            self.refresh();
        }
    }

    fn step(&mut self, by: isize) {
        self.go(self.index as isize + by);
    }

    fn open_current(&mut self) {
        self.reset_view();
        self.grid = false;
        self.opened_from_grid = Some(Instant::now());
        self.refresh();
    }

    fn show_grid(&mut self) {
        if self.files.len() > 1 {
            self.reset_view();
            self.grid = true;
            self.refresh();
        }
    }

    fn max_scroll(&self) -> f32 {
        let rows = self.files.len().div_ceil(self.columns());
        (rows as f32 * self.cell() - self.window_size().1).max(0.0)
    }

    fn reveal_selection(&mut self) {
        let (cell, height) = (self.cell(), self.window_size().1);
        let top = (self.index / self.columns()) as f32 * cell;
        self.scroll = self
            .scroll
            .max(top + cell - height)
            .min(top)
            .clamp(0.0, self.max_scroll());
    }

    // ---- zoom ----------------------------------------------------------

    fn zoom(&mut self, factor: f32, at: Option<(f32, f32)>) {
        let Some(image) = self.shown().map(Picture::shown_size) else {
            return;
        };
        let window = self.window_size();
        let scale = self.view.scale(image, window) * factor;
        let at = at.unwrap_or((window.0 / 2.0, window.1 / 2.0));
        self.view.zoom_to(scale, at, image, window);
        self.update_title();
        self.redraw();
    }

    fn actual_size(&mut self, at: Option<(f32, f32)>) {
        let Some(image) = self.shown().map(Picture::shown_size) else {
            return;
        };
        let scale = self.view.scale(image, self.window_size());
        self.zoom(1.0 / scale, at);
    }

    fn fit(&mut self) {
        self.view = View::default();
        self.update_title();
        self.redraw();
    }

    // ---- fullscreen ----------------------------------------------------

    fn toggle_fullscreen(&mut self) {
        unsafe {
            if let Some((style, placement)) = self.restore.take() {
                SetWindowLongPtrW(self.window, GWL_STYLE, style);
                let _ = SetWindowPlacement(self.window, &placement);
                let _ = SetWindowPos(
                    self.window,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
                );
            } else {
                let style = GetWindowLongPtrW(self.window, GWL_STYLE);
                let mut placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                let mut monitor = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let nearest = MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST);
                if GetWindowPlacement(self.window, &mut placement).is_err()
                    || !GetMonitorInfoW(nearest, &mut monitor).as_bool()
                {
                    return;
                }
                self.restore = Some((style, placement));
                SetWindowLongPtrW(
                    self.window,
                    GWL_STYLE,
                    style & !(WS_OVERLAPPEDWINDOW.0 as isize),
                );
                let r = monitor.rcMonitor;
                let _ = SetWindowPos(
                    self.window,
                    Some(HWND_TOP),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED,
                );
            }
        }
    }

    pub fn dpi_changed(&mut self) {
        let scale = self.ui_scale();
        if let Some(gfx) = &mut self.gfx {
            gfx.set_scale(scale);
        }
        self.redraw();
    }

    // ---- input ---------------------------------------------------------

    pub fn key(&mut self, key: VIRTUAL_KEY) {
        let columns = self.columns() as isize;
        match key {
            VK_ESCAPE if self.restore.is_some() => self.toggle_fullscreen(),
            VK_ESCAPE if !self.grid && self.selection => self.show_grid(),
            VK_ESCAPE => self.close(),
            VK_LEFT | VK_BACK | VK_PRIOR => self.step(-1),
            VK_RIGHT | VK_SPACE | VK_NEXT => self.step(1),
            VK_UP if self.grid => self.step(-columns),
            VK_DOWN if self.grid => self.step(columns),
            VK_HOME => self.go(0),
            VK_END => self.go(isize::MAX),
            VK_RETURN if self.grid => self.open_current(),
            VK_RETURN | VK_F11 | VK_F => self.toggle_fullscreen(),
            VK_G if self.grid => self.open_current(),
            VK_G => self.show_grid(),
            VK_OEM_PLUS | VK_ADD if !self.grid => self.zoom(1.25, None),
            VK_OEM_MINUS | VK_SUBTRACT if !self.grid => self.zoom(0.8, None),
            VK_0 | VK_NUMPAD0 if !self.grid => self.fit(),
            VK_1 | VK_NUMPAD1 if !self.grid => self.actual_size(None),
            _ => {}
        }
    }

    pub fn wheel(&mut self, notches: f32, at: (f32, f32)) {
        if self.grid {
            self.scroll = (self.scroll - notches * self.cell() / 2.0).clamp(0.0, self.max_scroll());
            self.request();
            self.redraw();
        } else {
            self.zoom(1.2f32.powf(notches), Some(at));
        }
    }

    fn cell_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        self.visible_cells().find(|&i| {
            let (left, top, w, h) = self.grid_rect(i);
            x >= left && x < left + w && y >= top && y < top + h
        })
    }

    pub fn mouse_down(&mut self, at: (f32, f32)) {
        if self.grid {
            self.pressed = self.cell_at(at);
        } else {
            self.drag = Some(at);
        }
        unsafe { SetCapture(self.window) };
    }

    pub fn mouse_move(&mut self, at: (f32, f32)) {
        let Some(from) = self.drag else { return };
        let Some(image) = self.shown().map(Picture::shown_size) else {
            return;
        };
        self.drag = Some(at);
        let window = self.window_size();
        self.view.drag(at.0 - from.0, at.1 - from.1, image, window);
        self.redraw();
    }

    pub fn mouse_up(&mut self, at: (f32, f32)) {
        let _ = unsafe { ReleaseCapture() };
        self.drag = None;
        if let Some(pressed) = self.pressed.take()
            && self.grid
            && self.cell_at(at) == Some(pressed)
        {
            self.index = pressed;
            self.open_current();
        }
    }

    pub fn double_click(&mut self, at: (f32, f32)) {
        let limit = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
        if self.grid || self.opened_from_grid.is_some_and(|t| t.elapsed() < limit) {
            return;
        }
        if self.view.is_fitted() {
            self.actual_size(Some(at));
        } else {
            self.fit();
        }
    }
}
