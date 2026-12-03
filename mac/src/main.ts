// The chrome renders from `view-model` events pushed by Rust, which owns all
// state; every interaction is an intent sent back via invoke.

const tauri = (window as any).__TAURI__;
const invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown> =
  tauri.core.invoke;
const listen: (event: string, cb: (e: { payload: unknown }) => void) => Promise<unknown> =
  tauri.event.listen;

interface TabVm {
  name: string;
  path: string;
  origin: "mine" | "team" | "external";
  pinned: boolean;
  current: boolean;
  missing: boolean;
  groups: string[];
}

interface ChipVm {
  key: string;
  label: string;
  count: number;
  current: boolean;
}

interface SidebarVm {
  name: string;
  path: string;
  origin: "mine" | "team" | "external";
  isClosed: boolean;
  lastWriteMs: number;
  current: boolean;
  snippet: string | null;
  hitLabel: string | null;
}

interface ViewModel {
  pinned: TabVm[];
  team: TabVm[];
  main: TabVm[];
  sidebar: SidebarVm[];
  title: string;
  status: string;
  counter: string;
  teamSet: boolean;
  teamDir: string | null;
  prevEnabled: boolean;
  nextEnabled: boolean;
  alwaysOnTop: boolean;
  empty: boolean;
  query: string;
  searchStatus: string;
  chips: ChipVm[];
  groupBar: boolean;
}

const el = (id: string) => document.getElementById(id)!;
const tb = {
  sidebar: el("btn-sidebar") as HTMLButtonElement,
  prev: el("btn-prev") as HTMLButtonElement,
  next: el("btn-next") as HTMLButtonElement,
  title: el("title"),
  status: el("status"),
  counter: el("counter"),
  share: el("btn-share") as HTMLButtonElement,
  team: el("btn-team") as HTMLButtonElement,
  folder: el("btn-folder") as HTMLButtonElement,
  keep: el("btn-keep") as HTMLButtonElement,
  float: el("btn-float") as HTMLButtonElement,
};
const sidebarEl = el("sidebar");
const sideList = el("side-list");
const search = el("search") as HTMLInputElement;
const searchClear = el("search-clear") as HTMLButtonElement;
const searchStatus = el("search-status");
const groupBar = el("group-bar");
const groupAsk = el("group-ask") as HTMLFormElement;
const groupAskLabel = el("group-ask-label");
const groupAskName = el("group-ask-name") as HTMLInputElement;
const strips = {
  pinned: el("strip-pinned"),
  team: el("strip-team"),
  main: el("strip-main"),
};

let vm: ViewModel | null = null;
let sidebarOpen = false;

// "MMM d, h:mm:ss tt" — the Windows sidebar/toolbar timestamp format.
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun",
                "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
function formatWrite(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  const h24 = d.getHours();
  const h = h24 % 12 || 12;
  const tt = h24 >= 12 ? "PM" : "AM";
  return `${MONTHS[d.getMonth()]} ${d.getDate()}, ${h}:${pad(d.getMinutes())}:${pad(d.getSeconds())} ${tt}`;
}

function makeTab(tab: TabVm): HTMLElement {
  const node = document.createElement("div");
  node.className = "tab" + (tab.current ? " selected" : "") + (tab.missing ? " missing" : "");
  node.title =
    tab.path +
    (tab.groups.length ? `\nIn: ${tab.groups.join(", ")}` : "") +
    (tab.missing ? "\nMissing: nothing is at that path" : "");
  if (tab.origin === "team") {
    const badge = document.createElement("span");
    badge.className = "badge";
    badge.textContent = "◆";
    badge.title = "From the team folder";
    node.appendChild(badge);
  } else if (tab.origin === "external") {
    const badge = document.createElement("span");
    badge.className = "badge ext";
    badge.textContent = "↗";
    badge.title = "Tagged in from outside your folders (HTML scripts are off)";
    node.appendChild(badge);
  }
  const name = document.createElement("span");
  name.textContent = tab.name;
  node.appendChild(name);
  const close = document.createElement("button");
  close.className = "close";
  close.textContent = "✕";
  close.title = "Close (hides until rewritten)";
  close.addEventListener("click", (e) => {
    e.stopPropagation();
    invoke("close_tab", { path: tab.path }).catch(() => {});
  });
  node.appendChild(close);
  node.addEventListener("click", () => invoke("select", { path: tab.path }).catch(() => {}));
  // Native context menu (pin/copy/export/close-others…) — Rust builds and
  // pops it at the cursor and routes clicks to the same commands as ours.
  node.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    invoke("tab_context", { path: tab.path, x: e.clientX, y: e.clientY }).catch(() => {});
  });
  return node;
}

function makeChip(chip: ChipVm): HTMLElement {
  const node = document.createElement("button");
  node.className = "chip" + (chip.current ? " on" : "");
  node.textContent = `${chip.label} ${chip.count}`;
  node.title =
    chip.key === "*" ? "Every group" : chip.key === "" ? "Files in no group" : `Group: ${chip.label}`;
  node.addEventListener("click", () => invoke("set_group", { key: chip.key }).catch(() => {}));
  return node;
}

// ---- New group name, asked for by the tab menu ----
let pendingAsk: { action: string; path: string } | null = null;
const ASK_LABELS: Record<string, string> = {
  move: "Move to new group:",
  tag: "Add to new group:",
  movefile: "Move file to new group:",
};
function askGroupName(action: string, path: string) {
  pendingAsk = { action, path };
  groupAskLabel.textContent = ASK_LABELS[action] ?? "New group:";
  groupAskName.value = "";
  groupAsk.hidden = false;
  groupAskName.focus();
  probe();
}
function endAsk() {
  pendingAsk = null;
  groupAsk.hidden = true;
  probe();
}
groupAsk.addEventListener("submit", (e) => {
  e.preventDefault();
  const name = groupAskName.value.trim();
  if (pendingAsk && name) {
    invoke("group_action", { ...pendingAsk, group: name }).catch(() => {});
  }
  endAsk();
});
el("group-ask-cancel").addEventListener("click", endAsk);
groupAskName.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    endAsk();
  }
});
listen("ask-group-name", (e) => {
  const p = e.payload as { action: string; path: string };
  askGroupName(p.action, p.path);
});

function makeSideRow(item: SidebarVm): HTMLElement {
  const row = document.createElement("div");
  row.className =
    "side-row" + (item.current ? " selected" : "") + (item.isClosed ? " closed" : "");
  row.title = item.path;
  const text = document.createElement("div");
  text.className = "side-text";
  const name = document.createElement("div");
  name.className = "side-name";
  name.textContent = item.name;
  const date = document.createElement("div");
  date.className = "side-date";
  date.textContent = formatWrite(item.lastWriteMs);
  text.append(name, date);
  if (item.snippet !== null) {
    const snip = document.createElement("div");
    snip.className = "side-snippet";
    snip.textContent = item.snippet;
    const hit = document.createElement("div");
    hit.className = "side-hit";
    hit.textContent = item.hitLabel ?? "";
    text.append(snip, hit);
  }
  row.appendChild(text);
  const trash = document.createElement("button");
  trash.className = "side-trash";
  trash.textContent = "\u{1F5D1}";
  trash.title = "Delete file (moves to Trash)";
  trash.addEventListener("click", (e) => {
    e.stopPropagation();
    invoke("trash_file", { path: item.path }).catch(() => {});
  });
  row.appendChild(trash);
  // Clicking a greyed (closed) doc reopens its tab; Rust handles both cases.
  row.addEventListener("click", () => invoke("select", { path: item.path }).catch(() => {}));
  return row;
}

function render() {
  if (!vm) return;
  tb.title.textContent = vm.title;
  tb.status.textContent = vm.status;
  tb.counter.textContent = vm.counter;
  tb.prev.disabled = !vm.prevEnabled;
  tb.next.disabled = !vm.nextEnabled;
  tb.share.hidden = !vm.teamSet;
  tb.team.classList.toggle("dim", !vm.teamSet);
  tb.team.title = vm.teamSet
    ? `Team folder: ${vm.teamDir}\nClick to open · right-click to change or clear`
    : "Team folder (not set) — click to choose a shared folder to watch alongside yours";
  tb.float.classList.toggle("on", vm.alwaysOnTop);

  strips.pinned.hidden = vm.pinned.length === 0;
  strips.team.hidden = vm.team.length === 0;
  strips.pinned.replaceChildren(...vm.pinned.map(makeTab));
  strips.team.replaceChildren(...vm.team.map(makeTab));
  strips.main.replaceChildren(...vm.main.map(makeTab));
  groupBar.hidden = !vm.groupBar;
  groupBar.replaceChildren(...(vm.groupBar ? vm.chips.map(makeChip) : []));

  sideList.replaceChildren(...vm.sidebar.map(makeSideRow));
  // Rust is the source of truth for the query (the `find` verb sets it too),
  // but never overwrite what's being typed.
  if (document.activeElement !== search && search.value.trim() !== vm.query) {
    search.value = vm.query;
  }
  searchClear.hidden = search.value.length === 0;
  searchStatus.hidden = vm.searchStatus === "";
  searchStatus.textContent = vm.searchStatus;

  const selected = document.querySelector(".tab.selected");
  if (selected) selected.scrollIntoView({ block: "nearest", inline: "nearest" });

  probe();
}

// The chrome reports its real geometry so Rust can place the content webview:
// viewport height (titlebar offset derivation), content top (toolbar + visible
// strips) and content left (sidebar width when open).
function probe() {
  invoke("layout_probe", {
    chromeViewportH: window.innerHeight,
    contentTop: strips.main.getBoundingClientRect().bottom,
    contentLeft: sidebarOpen ? 230 : 0,
  }).catch(() => {});
}

function toggleSidebar() {
  sidebarOpen = !sidebarOpen;
  sidebarEl.hidden = !sidebarOpen;
  tb.sidebar.classList.toggle("on", sidebarOpen);
  probe();
}

tb.sidebar.addEventListener("click", toggleSidebar);

// ---- Folder search ----
function sendQuery() {
  searchClear.hidden = search.value.length === 0;
  invoke("set_query", { query: search.value }).catch(() => {});
}
function clearSearch() {
  search.value = "";
  sendQuery();
  search.focus();
}
search.addEventListener("input", sendQuery);
searchClear.addEventListener("click", clearSearch);
search.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    clearSearch();
  } else if (e.key === "Enter") {
    // Enter takes the top row; once on a result it walks the matches, then the
    // next file. Shift reverses. The key that got you here keeps you moving.
    e.preventDefault();
    invoke("search_enter", { backwards: e.shiftKey }).catch(() => {});
  }
});
function showSearch(query: string | null, focus: boolean) {
  if (!sidebarOpen) toggleSidebar();
  if (query !== null) search.value = query;
  searchClear.hidden = search.value.length === 0;
  if (focus) {
    search.focus();
    search.select();
  }
}
tb.prev.addEventListener("click", () => invoke("step_nav", { delta: -1 }).catch(() => {}));
tb.next.addEventListener("click", () => invoke("step_nav", { delta: 1 }).catch(() => {}));
tb.share.addEventListener("click", () => invoke("share_copy").catch(() => {}));
tb.share.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  invoke("share_move").catch(() => {});
});
tb.team.addEventListener("click", () => invoke("team_click").catch(() => {}));
tb.team.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  invoke("team_context").catch(() => {});
});
tb.folder.addEventListener("click", () => invoke("open_watch_dir").catch(() => {}));
tb.folder.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  invoke("change_watch_dir").catch(() => {});
});
tb.keep.addEventListener("click", () => invoke("keep").catch(() => {}));
tb.keep.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  invoke("pick_keep_dir").catch(() => {});
});
tb.float.addEventListener("click", () => invoke("toggle_always_on_top").catch(() => {}));


// ---- Update banner (mirrors the Windows UpdateBanner UX) ----
const banner = el("update-banner");
const bannerMsg = el("update-msg");
const bannerInstall = el("update-install") as HTMLButtonElement;

function setBanner(visible: boolean) {
  banner.hidden = !visible;
  probe(); // the banner shifts the strips down; report the new content top
}

bannerInstall.addEventListener("click", () => {
  bannerInstall.disabled = true;
  bannerInstall.textContent = "Downloading…";
  invoke("install_update").catch((e) => {
    bannerInstall.disabled = false;
    bannerInstall.textContent = "Install now";
    bannerMsg.textContent = `Update failed: ${e}`;
  });
});
el("update-notes").addEventListener("click", () => invoke("open_releases").catch(() => {}));
el("update-dismiss").addEventListener("click", () => setBanner(false));

window.addEventListener("resize", probe);
probe();

// listen() registration is itself async — request the state only once the
// handlers are actually attached, or the response event lands on no one.
Promise.all([
  listen("view-model", (e) => {
    vm = e.payload as ViewModel;
    render();
  }),
  listen("toggle-sidebar", () => toggleSidebar()),
  listen("show-search", (e) => {
    const p = e.payload as { query: string | null; focus: boolean };
    showSearch(p.query, p.focus);
  }),
  listen("update-available", (e) => {
    const u = e.payload as { version: string };
    bannerMsg.textContent = `Version ${u.version} is available.`;
    setBanner(true);
  }),
  listen("update-progress", (e) => {
    const pr = e.payload as { receivedMb: number; totalMb: number | null };
    bannerInstall.textContent = pr.totalMb
      ? `Downloading… ${pr.receivedMb.toFixed(0)} / ${pr.totalMb.toFixed(0)} MB`
      : `Downloading… ${pr.receivedMb.toFixed(0)} MB`;
  }),
]).then(() => invoke("request_view_model")).catch(() => {});
