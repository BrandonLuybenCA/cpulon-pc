// CPULON PC chrome — tab bar, address bar, downloads, settings.
// Talks to Rust through window.__TAURI__ (withGlobalTauri).

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const START_URL = "cpulon:start";
const SEARCH_URL = "https://duckduckgo.com/?q=";

let tabs = [];          // { label, url, title }
let activeLabel = null;
let downloads = [];    // { url, filename, path, status }
let bookmarks = [];
let downloadTarget = "";
let downloadsDir = "";

const $ = (id) => document.getElementById(id);

function chromeHeight() {
  return $("chrome").offsetHeight || 96;
}

function fmtBytes(n) {
  if (!n && n !== 0) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0, v = n;
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i++; }
  return v.toFixed(v >= 100 || i === 0 ? 0 : 1) + " " + units[i];
}

function displayTitle(tab) {
  if (tab.url === START_URL || tab.url === "" ) return "New Tab";
  if (tab.title) return tab.title;
  try {
    const u = new URL(tab.url);
    return u.hostname.replace(/^www\./, "");
  } catch { return tab.url; }
}

function renderTabs() {
  const el = $("tabs");
  el.innerHTML = "";
  for (const tab of tabs) {
    const div = document.createElement("div");
    div.className = "tab" + (tab.label === activeLabel ? " active" : "");
    const title = document.createElement("span");
    title.className = "tab-title";
    title.textContent = displayTitle(tab);
    const close = document.createElement("button");
    close.className = "tab-close";
    close.textContent = "✕";
    close.title = "Close tab";
    close.onclick = (e) => { e.stopPropagation(); closeTab(tab.label); };
    div.appendChild(title);
    div.appendChild(close);
    div.onclick = () => switchTab(tab.label);
    el.appendChild(div);
  }
}

function renderOmnibox() {
  const tab = tabs.find((t) => t.label === activeLabel);
  $("omnibox").value = tab && tab.url !== START_URL ? tab.url : "";
  const star = $("bookmark-star");
  const isBm = tab && bookmarks.some((b) => b.url === tab.url);
  star.textContent = isBm ? "★" : "☆";
  star.classList.toggle("saved", !!isBm);
}

function renderBookmarks() {
  const bar = $("bookmarks-bar");
  bar.innerHTML = "";
  for (const b of bookmarks) {
    const btn = document.createElement("button");
    btn.className = "bm";
    btn.textContent = b.title || b.url;
    btn.title = b.url;
    btn.onclick = () => navigateActive(b.url);
    btn.oncontextmenu = async (e) => {
      e.preventDefault();
      await invoke("remove_bookmark", { url: b.url });
      await loadBookmarks();
    };
    bar.appendChild(btn);
  }
}

function renderDownloads() {
  const list = $("dl-list");
  if (!downloads.length) {
    list.innerHTML = '<p class="empty">Nothing downloaded yet.</p>';
  } else {
    list.innerHTML = "";
    for (const d of [...downloads].reverse()) {
      const item = document.createElement("div");
      item.className = "dl-item";
      const status = d.status === "done" ? "done" : d.status === "failed" ? "fail" : "busy";
      const statusText = d.status === "done" ? "Saved" : d.status === "failed" ? "Failed" : "Downloading…";
      item.innerHTML =
        `<span class="dl-status ${status}">${statusText}</span>` +
        `<div class="dl-name"></div><div class="dl-meta"></div>`;
      item.querySelector(".dl-name").textContent = d.filename;
      item.querySelector(".dl-meta").textContent = d.path;
      list.appendChild(item);
    }
  }
  const active = downloads.filter((d) => d.status === "downloading").length;
  const badge = $("dl-badge");
  badge.hidden = active === 0;
  badge.textContent = String(active);
  $("dl-target").textContent = downloadTarget || downloadsDir || "Downloads";
}

async function loadBookmarks() {
  bookmarks = await invoke("get_bookmarks");
  renderBookmarks();
  renderOmnibox();
}

async function loadTarget() {
  downloadTarget = await invoke("get_download_target");
  downloadsDir = await invoke("get_downloads_dir");
  renderDownloads();
}

async function refreshDrives() {
  const box = $("target-options");
  box.innerHTML = "";
  const drives = await invoke("list_usb_drives");
  const options = [
    { label: "Downloads folder", path: downloadsDir, free: null },
    ...drives.map((d) => ({
      label: `USB — ${d.name || "USB drive"} (${d.mount_point})`,
      path: d.mount_point,
      free: d.free_space,
    })),
  ];
  for (const opt of options) {
    if (!opt.path) continue;
    const btn = document.createElement("button");
    btn.className = "target-option" + (downloadTarget === opt.path ? " selected" : "");
    const name = document.createElement("span");
    name.textContent = opt.label + (downloadTarget === opt.path ? "  ✓" : "");
    const free = document.createElement("span");
    free.className = "free";
    free.textContent = opt.free != null ? fmtBytes(opt.free) + " free" : "";
    btn.appendChild(name);
    btn.appendChild(free);
    btn.onclick = async () => {
      await invoke("set_download_target", { path: opt.path });
      await loadTarget();
      await refreshDrives();
    };
    box.appendChild(btn);
  }
  if (!drives.length) {
    const p = document.createElement("p");
    p.className = "hint";
    p.textContent = "No USB drive found. Plug one in and hit refresh.";
    box.appendChild(p);
  }
}

function resolveInput(text) {
  const t = text.trim();
  if (!t) return null;
  if (/^https?:\/\//i.test(t)) return t;
  if (/^[a-z0-9-]+(\.[a-z0-9-]+)+(\/\S*)?$/i.test(t) && !/\s/.test(t)) {
    return "https://" + t;
  }
  return SEARCH_URL + encodeURIComponent(t);
}

async function newTab(url) {
  const label = await invoke("create_tab", { url: url || START_URL, chromeHeight: chromeHeight() });
  tabs.push({ label, url: url || START_URL, title: "" });
  activeLabel = label;
  renderTabs();
  renderOmnibox();
  await invoke("layout_tabs", { chromeHeight: chromeHeight() });
}

async function switchTab(label) {
  if (label === activeLabel) return;
  activeLabel = label;
  await invoke("switch_tab", { label });
  await invoke("layout_tabs", { chromeHeight: chromeHeight() });
  renderTabs();
  renderOmnibox();
}

async function closeTab(label) {
  await invoke("close_tab", { label });
  tabs = tabs.filter((t) => t.label !== label);
  if (activeLabel === label) {
    const next = tabs[tabs.length - 1];
    if (next) {
      activeLabel = next.label;
      await invoke("switch_tab", { label: next.label });
    } else {
      activeLabel = null;
      await newTab();
      return;
    }
  }
  renderTabs();
  renderOmnibox();
}

async function navigateActive(url) {
  const tab = tabs.find((t) => t.label === activeLabel);
  if (!tab) return;
  if (url === START_URL) {
    await closeTab(tab.label);
    await newTab(START_URL);
    return;
  }
  tab.url = url;
  tab.title = "";
  renderTabs();
  renderOmnibox();
  await invoke("navigate_tab", { label: tab.label, url });
}

function togglePanel(id) {
  const panel = $(id);
  const other = id === "downloads-panel" ? $("settings-panel") : $("downloads-panel");
  other.hidden = true;
  panel.hidden = !panel.hidden;
  if (!panel.hidden) {
    panel.style.top = (chromeHeight() + 4) + "px";
  }
}

async function init() {
  await loadBookmarks();
  await loadTarget();

  $("new-tab").onclick = () => newTab();
  $("back").onclick = () => activeLabel && invoke("tab_back", { label: activeLabel });
  $("forward").onclick = () => activeLabel && invoke("tab_forward", { label: activeLabel });
  $("reload").onclick = () => activeLabel && invoke("tab_reload", { label: activeLabel });
  $("home").onclick = () => navigateActive(START_URL);
  $("downloads-btn").onclick = () => { renderDownloads(); togglePanel("downloads-panel"); };
  $("settings-btn").onclick = () => { refreshDrives(); togglePanel("settings-panel"); };
  $("dl-close").onclick = () => { $("downloads-panel").hidden = true; };
  $("settings-close").onclick = () => { $("settings-panel").hidden = true; };
  $("dl-change-target").onclick = () => { $("downloads-panel").hidden = true; refreshDrives(); togglePanel("settings-panel"); };
  $("refresh-drives").onclick = () => refreshDrives();
  $("clear-history").onclick = async () => { await invoke("clear_history"); };

  $("bookmark-star").onclick = async () => {
    const tab = tabs.find((t) => t.label === activeLabel);
    if (!tab || !tab.url || tab.url === START_URL) return;
    if (bookmarks.some((b) => b.url === tab.url)) {
      await invoke("remove_bookmark", { url: tab.url });
    } else {
      await invoke("add_bookmark", { title: displayTitle(tab), url: tab.url });
    }
    await loadBookmarks();
  };

  $("omnibox").addEventListener("keydown", (e) => {
    if (e.key !== "Enter") return;
    const url = resolveInput(e.target.value);
    if (url) navigateActive(url);
    e.target.blur();
  });
  $("omnibox").addEventListener("focus", (e) => e.target.select());

  // Tab updates coming from Rust (navigation + title changes).
  await listen("tab-updated", (e) => {
    const { label, url, title } = e.payload;
    const tab = tabs.find((t) => t.label === label);
    if (!tab) return;
    let changed = false;
    if (url && url !== tab.url) {
      tab.url = url;
      changed = true;
      if (url.startsWith("http")) {
        setTimeout(() => {
          invoke("add_history", { title: tab.title || url, url }).catch(() => {});
        }, 800);
      }
    }
    if (title && title !== tab.title) { tab.title = title; changed = true; }
    if (changed) {
      renderTabs();
      if (label === activeLabel) renderOmnibox();
    }
  });

  await listen("download-started", (e) => {
    downloads.push({ url: e.payload.url, filename: e.payload.filename, path: e.payload.path, status: "downloading" });
    renderDownloads();
  });
  await listen("download-finished", (e) => {
    const d = downloads.find((x) => x.path === e.payload.path || x.url === e.payload.url);
    if (d) d.status = e.payload.success ? "done" : "failed";
    renderDownloads();
  });

  // Keep the tab webviews fitted under the chrome (bookmarks bar changes its height).
  let lastW = window.innerWidth, lastH = window.innerHeight, lastBm = bookmarks.length;
  setInterval(() => {
    if (window.innerWidth !== lastW || window.innerHeight !== lastH || bookmarks.length !== lastBm) {
      lastW = window.innerWidth; lastH = window.innerHeight; lastBm = bookmarks.length;
      invoke("layout_tabs", { chromeHeight: chromeHeight() }).catch(() => {});
    }
  }, 300);

  await newTab(START_URL);
}

init().catch((err) => {
  document.body.innerHTML = "<p style='padding:20px;color:#fff'>CPULON failed to start: " + err + "</p>";
});
