# BlinkImg

## [⬇ Download for Windows](https://github.com/rohvynx7/BlinkImg/releases/latest/download/BlinkImg-Setup.exe)

Prefer no install? [Portable zip](https://github.com/rohvynx7/BlinkImg/releases/latest/download/BlinkImg-portable.zip).

A small, quick photo viewer for Windows. It shows pictures and does nothing
else: no editing, no library, no account.

- One small executable, written in Rust
- Draws on the GPU with Direct2D
- Shows a quick preview first, then the full picture
- Select a hundred files, press Enter, and they open in one window as a grid

## Formats

JPG, PNG, WebP, GIF (animated), BMP, TIFF, AVIF and HEIC.

Decoding goes through the codecs built into Windows. AVIF needs the
"AV1 Video Extension" and HEIC needs the "HEIF Image Extensions" from the
Microsoft Store.

## Controls

| Key or mouse | Action |
| --- | --- |
| Left / Right, Space, Backspace | Previous or next picture |
| Home / End | First or last |
| Mouse wheel, + / - | Zoom |
| Drag | Pan |
| 0 | Fit to window |
| 1 | Actual size |
| Double-click | Switch between fit and actual size |
| F, F11, Enter | Fullscreen |
| G | Grid of everything in the list |
| Esc | Leave fullscreen, go back to the grid, or quit |

## Speed

Time until a picture appears on screen, on a 4-thread laptop with a warm disk
cache and generated JPEGs. Median of 7 launches.

| Test | Time |
| --- | --- |
| One 4K photo | 150 ms |
| One 48 MP photo | 170 ms (preview first, full quality about 0.4 s later) |
| 100 photos of 24 MP, first one visible | 320 ms |
| 100 photos of 24 MP, whole grid | 2 s, or under 1 s if they carry camera thumbnails |

To measure on your own machine:

```
blinkimg.exe --timing report.txt photo.jpg
```

## Building

You need Rust and the Visual Studio C++ Build Tools.

```
cargo build --release
```

The installer is built with [Inno Setup](https://jrsoftware.org/isinfo.php)
from `installer/blinkimg.iss`. Pushing a `v*` tag builds the installer and a
portable zip and attaches both to a release.

## Not yet

- Embedded color profiles are ignored, so wide-gamut photos can look a little flat
- Animated WebP shows its first frame
- ARM64 builds

## License

MIT, by Rohit ([rohvynx7](https://github.com/rohvynx7))
