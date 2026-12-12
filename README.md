# CPULON PC

CPULON for Windows — the same tiny browser from iPhone, now on PC.

**Tiny:** built with [Tauri](https://tauri.app), so it runs on the Edge
(WebView2) engine already on Windows. The whole app is one small exe,
a few MB — no 100MB+ Electron download, no install. Just run it.

**USB downloads:** the headline feature. Open Settings (⚙️), pick a USB
drive as the download location, and every download goes straight onto
the drive. Plug a drive in, hit refresh if it doesn't show up.

## Features (v0.1.0)

- Tabs (real tabs — each one keeps its page when you switch)
- Address bar with search (DuckDuckGo) and URL detection
- Back / forward / reload / home
- Bookmarks bar (right-click a bookmark to remove it)
- History (cleared from Settings)
- Download manager with USB drive targets + free-space readout
- Start page with quick links

## Build it

Requires Rust (stable) and Node 20+. The GitHub Actions workflow
(`.github/workflows/build-windows.yml`) builds the Windows exe on every
push to `main` and attaches it to the `v0.1.0` release.

Locally on Windows:

```powershell
npm install
npx tauri build
```

The portable exe lands at `src-tauri/target/release/cpulon-pc.exe`
(no install needed — WebView2 ships with Windows 10/11).

## How it works

- The chrome (tab bar, address bar, panels) is the main window's webview.
- Each tab is a child webview inside the same window (Tauri's
  multiwebview API), so switching tabs never reloads the page.
- Downloads are intercepted with `on_download` and written directly to
  the folder you picked — Downloads by default, or any removable drive.
- USB drives are listed with the `sysinfo` crate (`is_removable`).

## License

MIT. CPULON is Brandon Luyben's browser — iPhone version in
[BrandonLuybenCA/cpulon](https://github.com/BrandonLuybenCA/cpulon).
