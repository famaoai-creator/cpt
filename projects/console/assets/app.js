// cpt console: draws cpt.panel/1 panels in the layouts of console.toml, with Kyberion's
// UI kit (the A2UI `kyberion-base` catalog, served at /ui/; see assets/kyberion-ui/SOURCE.json).
// Extension points (for view scripts declared in ext/console.toml):
//   CptConsole.registerView(type, (el, view, ctx) => {...})   a view type
//   CptConsole.registerCell(kind, (value, row) => Node|string) a cell kind
//   CptConsole.h(tag, attrs, ...children)                     DOM helper (text is never parsed as HTML)
//   CptConsole.kb(type, props, ...children)                   one kit component (ui:table, ui:metric, ...)
//   CptConsole.renderA2UI(el, components, {onAction})         a flat A2UI component list
// A panel may also give a view {type: "a2ui", components: [...]} without any script.
import { renderComponent, renderA2UI, KB_STATUS_MESSAGE_KEYS } from "/ui/kyberion-ui.js";

// ---------------------------------------------------------------- key & API
const m = /[#&]k=([0-9a-f]+)/.exec(location.hash);
if (m) { sessionStorage.setItem("cpt-console-key", m[1]); history.replaceState(null, "", location.pathname + location.search); }
const KEY = sessionStorage.getItem("cpt-console-key") || "";

async function api(method, path, body) {
  const r = await fetch(path, { method, headers: { "X-Cpt-Console": KEY, "Content-Type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body), cache: "no-store" });
  let j; try { j = await r.json(); } catch { j = { error: `HTTP ${r.status}` }; }
  if (!r.ok) throw new Error(j.error || `HTTP ${r.status}`);
  return j;
}

// ---------------------------------------------------------------- DOM helper
function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k === "class") el.className = v;
    else if (k === "text") el.textContent = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "style") for (const [p, x] of Object.entries(v)) el.style.setProperty(p, x);
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of kids.flat()) if (c !== undefined && c !== null && c !== false) el.append(c instanceof Node ? c : String(c));
  return el;
}
const $ = (id) => document.getElementById(id);

// ---------------------------------------------------------------- the kit
let MESSAGES = {};
let kbSeq = 0;
const kitOptions = (onAction) => ({ locale: S.desc?.config.locale || "ja", messages: MESSAGES, onAction });
// Where a container component takes its children.
const SLOTS = { "ui:settings-group": ".kb-settings-group__rows", "ui:setting-row": ".kb-setting-row__control", "ui:disclosure": ".kb-disclosure__body" };
// One kit component; DOM children go into its slot (sections, stacks, grids: the root).
function kb(type, props, ...kids) {
  let onAction;
  if (props && typeof props.onAction === "function") { onAction = props.onAction; props = { ...props }; delete props.onAction; }
  const el = renderComponent({ id: `kb${++kbSeq}`, type, props: props || {} }, kitOptions(onAction));
  if (!el) return h("span", {});
  const slot = (SLOTS[type] && el.querySelector(SLOTS[type])) || el;
  for (const c of kids.flat()) if (c !== undefined && c !== null && c !== false) slot.append(c instanceof Node ? c : String(c));
  return el;
}
// A kit field (ui:text-field, ui:select, ui:segmented, ui:textarea, ui:switch, ui:checkbox):
// its element, and its value as the person leaves it.
function field(type, props, onChange) {
  const box = { value: props.value ?? (type === "ui:switch" || type === "ui:checkbox" ? false : "") };
  box.el = kb(type, { name: props.name || `f${kbSeq}`, ...props, onAction: (a) => { if (a.id === "field.change") { box.value = a.payload.value; if (onChange) onChange(a.payload.value); } } });
  box.input = box.el.querySelector("input, textarea, select");
  box.get = () => (typeof box.value === "string" ? box.value : box.value);
  return box;
}
const opts = (values, labels) => values.map((v, i) => ({ value: v, label: labels ? labels[i] : v || "—" }));
// A button with the kit's look: primary | secondary | danger | ghost.
function btn(label, variant, onclick, attrs) {
  return h("button", { type: "button", class: `kb-btn kb-btn--${variant || "secondary"}${attrs?.small ? " kb-btn--sm" : ""}`, onclick, ...(attrs || {}), small: undefined }, label);
}
const TONE = { ok: "success", warn: "warning", bad: "danger", info: "info", muted: "neutral" };
// cpt's words, toned (as the text views mark them).
const WORD_TONE = {
  running: "success", accepted: "success", decided: "success", confirmed: "success", done: "success", active: "success",
  delivered: "warning", decide: "warning", reopened: "warning", stated: "warning", proposed: "warning", held: "warning", waiting: "warning",
  aborted: "danger", rejected: "danger", stopped: "danger", failed: "danger", withdrawn: "neutral",
};
const badgeEl = (label, tone) => kb("ui:badge", { label: String(label), tone: tone || WORD_TONE[String(label)] || "neutral" });
const isKitStatus = (v) => typeof v === "string" && Object.prototype.hasOwnProperty.call(KB_STATUS_MESSAGE_KEYS, v);

  // ---------------------------------------------------------------- words
  const WORDS = {
    ja: { all: "すべて", compartments: "コンパートメント", refresh: "読み直す", pause: "自動更新を止める", resume: "自動更新を再開", paused: "停止中", updated: "更新", live: "ライブ", liveHint: "変わるとすぐ読み直します（cpt の記録を見ています）",
      settings: "設定", theme: "テーマ", palette: "コマンド", help: "キー操作", close: "閉じる", cancel: "やめる", ok: "実行", save: "保存", filter: "絞り込み…",
      nothing: "ありません", actions: "できること", raw: "元のデータ", copied: "コピーしました", opened: "端末を開きました。端末で答えてください。",
      reason: "理由", answer: "答え", note: "補足（任意）", problems: "設定の問題", look: "表示", layouts: "レイアウト", keys: "キー", file: "ファイル", ext: "拡張",
      density: "密度", comfortable: "ゆったり", compact: "詰める", accent: "アクセント色", scale: "文字の大きさ", locale: "言語", seconds: "更新の間隔（秒）", start: "最初に開くレイアウト",
      layout: "レイアウト", title: "見出し", columns: "列数", panel: "パネル", span: "幅", rows: "高さ", add: "パネルを足す", newLayout: "新しいレイアウト", del: "削除",
      saved: "保存しました", notSaved: "保存できません", name: "名前", up: "上へ", down: "下へ", preview: "配置", surface: "質問に答える拡張",
      noSurface: "（なし：拡張の質問は端末で答えます）", extPanels: "拡張のパネル", extViews: "表示スクリプト", fileHint: "コメントは残ります。保存の前に検査します。",
      confirm: "確認", go: "移動", terminalCmd: "端末で実行するコマンド", deleteLayout: "このレイアウトを消しますか", searchCmd: "コマンドを入力…",
      switchTo: "レイアウト", compartmentFilter: "コンパートメントで絞る", kbd: "キー", cmd: "コマンド",
      operator: "運用者のファイル", acting: "あなたとして操作できます", viewOnly: "見るだけ", viewOnlyHint: "端末で cpt-console gui を起動すると、この画面から承認・判定・回答ができます",
      accept: "承認する", pick: "ファイルを選ぶ", newFile: "新しいファイル（ext/x.toml など）", changedFiles: "承認後に変わったファイル", allAccepted: "承認どおりです",
      opHint: "保存すると、承認するまでこのファイルに頼る自動の処理は止まります。", done: "済みました", working: "実行中", required: "必須です",
      llms: "LLM・モデル", compartments2: "コンパートメント", contracts: "LLM の契約（connections.toml）", builtinLlm: "組み込み（設定は契約を作って）", agent: "エージェント",
      defModel: "既定のモデル", allowedModels: "使ってよいモデル（カンマか改行区切り。空なら制限なし）", effort: "既定のエフォート", newContract: "新しい契約", contractName: "契約の名前（例: b-sonnet）",
      remove: "外す", detected: "この機械で見つかった LLM", addToConn: "契約に足す", inConn: "定義済み", notUsable: "cpt run ではまだ使えません", windows: "コンテクストの窓（models.toml）",
      modelId: "モデル ID（末尾 * で前方一致）", context: "コンテクスト（トークン）", output: "出力（トークン）", yours: "あなたの設定", builtinTable: "cpt の表", needAccept: "保存しました。承認すると有効になります。",
      compartment: "コンパートメント", allow: "使ってよいもの（allow）", roles: "役割（role）", roleName: "名前", roleLlms: "使う LLM（空欄=制限なし）", roleConns: "使う接続（空欄=制限なし）",
      roleWrite: "書けるフォルダ（空欄=制限なし）", roleShell: "シェル", roleInstr: "最初に渡す指示のファイル", addRole: "役割を足す", rawLabel: "ラベルを直接編集", other: "そのほか（直接編集で）",
      noAct: "選んだ行にできることはありません（↑↓で行を選び、a で最初の操作）",
      labelSaved: "ラベルを書きました（監査ログに残ります）", unset: "（なし）", month: "月", week: "週", listView: "一覧", today: "今日", prev: "前へ", next: "次へ", ahead: "これから", view: "表示",
      when: "いつ", ends: "終わり", noteWord: "メモ", timeOptional: "時刻（任意）", style: "デザイン", styleHint: "Kyberion のデザインスタイル（KDS）", accentHint: "既定（#2f6fed）ならスタイルの色のまま", behaviour: "動き",
      allowMore: "そのほか（ホスト名など、カンマ区切り）", allowHint: "このコンパートメントの作業が使ってよい LLM・接続・ホスト", rolesHint: "役割ごとに、使えるものと書ける場所を allow より狭めます", },
    en: { all: "All", compartments: "Compartments", refresh: "Refresh", pause: "Pause updates", resume: "Resume updates", paused: "paused", updated: "updated", live: "live", liveHint: "Panels read again as soon as something changes (cpt's record is followed)",
      settings: "Settings", theme: "Theme", palette: "Commands", help: "Keys", close: "Close", cancel: "Cancel", ok: "Run", save: "Save", filter: "Filter…",
      nothing: "Nothing", actions: "Actions", raw: "Raw data", copied: "Copied", opened: "A terminal opened: answer there.",
      reason: "Reason", answer: "Answer", note: "Note (optional)", problems: "Settings problems", look: "Look", layouts: "Layouts", keys: "Keys", file: "File", ext: "Extensions",
      density: "Density", comfortable: "Comfortable", compact: "Compact", accent: "Accent", scale: "Text size", locale: "Language", seconds: "Refresh every (s)", start: "Layout shown first",
      layout: "Layout", title: "Title", columns: "Columns", panel: "Panel", span: "Width", rows: "Height", add: "Add a panel", newLayout: "New layout", del: "Delete",
      saved: "Saved", notSaved: "Not saved", name: "Name", up: "Up", down: "Down", preview: "Arrangement", surface: "Extension that answers questions",
      noSurface: "(none: extensions' questions are answered at the terminal)", extPanels: "Extension panels", extViews: "View scripts", fileHint: "Comments are kept. Checked before it is saved.",
      confirm: "Confirm", go: "Go", terminalCmd: "Command run in the terminal", deleteLayout: "Delete this layout?", searchCmd: "Type a command…",
      switchTo: "Layout", compartmentFilter: "Show compartment", kbd: "Key", cmd: "Command",
      operator: "Operator's files", acting: "Acting for you", viewOnly: "View only", viewOnlyHint: "Start cpt-console gui at a terminal to accept, review and answer from here",
      accept: "Accept", pick: "Pick a file", newFile: "New file (ext/x.toml, ...)", changedFiles: "Changed since accepted", allAccepted: "As accepted",
      opHint: "Once saved, what relies on this file stops until you accept it.", done: "Done", working: "Working", required: "needed",
      llms: "LLMs & models", compartments2: "Compartments", contracts: "LLM contracts (connections.toml)", builtinLlm: "Built in (make a contract to set it)", agent: "Agent",
      defModel: "Default model", allowedModels: "Models it may use (comma or line separated; empty: any)", effort: "Default effort", newContract: "New contract", contractName: "Contract name (b-sonnet, ...)",
      remove: "Remove", detected: "LLMs found on this machine", addToConn: "Add as a contract", inConn: "defined", notUsable: "not usable by cpt run yet", windows: "Context windows (models.toml)",
      modelId: "Model id (trailing * covers versions)", context: "Context (tokens)", output: "Output (tokens)", yours: "Yours", builtinTable: "cpt's table", needAccept: "Saved. It applies once you accept it.",
      compartment: "Compartment", allow: "What it may use (allow)", roles: "Roles", roleName: "Name", roleLlms: "LLMs (empty: no limit)", roleConns: "Connections (empty: no limit)",
      roleWrite: "Folders it writes (empty: no limit)", roleShell: "Shell", roleInstr: "Instructions file", addRole: "Add a role", rawLabel: "Edit the label directly", other: "Others (edit directly)",
      noAct: "Nothing to do on the focused row (arrows pick a row, a runs its first action)",
      labelSaved: "The label is written (recorded in the audit log)", unset: "(none)", month: "Month", week: "Week", listView: "List", today: "Today", prev: "Previous", next: "Next", ahead: "Ahead", view: "View",
      when: "When", ends: "Ends", noteWord: "Note", timeOptional: "Time (optional)", style: "Design", styleHint: "Kyberion's design style (KDS)", accentHint: "The default (#2f6fed) keeps the style's color", behaviour: "Behaviour",
      allowMore: "Others (hosts, ..., comma separated)", allowHint: "The LLMs, connections and hosts this compartment's work may use", rolesHint: "Each role narrows what it may use and write, within allow", },
  };
let T = WORDS.ja;

// ---------------------------------------------------------------- state
const S = { desc: null, layout: null, compartment: null, paused: false, frames: [], focus: -1, timers: [], themeOverride: null };

// ---------------------------------------------------------------- registries (extension points)
const views = new Map();
const cells = new Map();
window.CptConsole = Object.freeze({
  registerView(type, fn) { if (typeof type === "string" && typeof fn === "function") { views.set(type, fn); rerenderAll(); } },
  registerCell(kind, fn) { if (typeof kind === "string" && typeof fn === "function") { cells.set(kind, fn); rerenderAll(); } },
  h, kb, renderA2UI: (el, components, o) => renderA2UI(el, components, { ...kitOptions(o && o.onAction) }),
  version: "cpt.console/2",
});

// ---------------------------------------------------------------- cells
const fmtTime = (s) => { if (!s) return "—"; const d = new Date(typeof s === "number" && s < 1e11 ? s * 1000 : s); /* unix seconds, else ms or RFC 3339 */ if (isNaN(d)) return String(s); return d.toLocaleString(S.desc?.config.locale === "en" ? "en" : "ja", { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" }); };
const fmtTokens = (n) => n == null ? "—" : n >= 1e6 ? (n / 1e6).toFixed(1) + "M" : n >= 1e3 ? Math.round(n / 1e3) + "k" : String(n);
const plain = (v) => v == null ? "" : typeof v === "object" ? JSON.stringify(v) : String(v);
cells.set("text", (v) => v == null || v === "" ? "—" : plain(v));
cells.set("code", (v) => v == null || v === "" ? "—" : h("code", { class: "mono", text: String(v) }));
cells.set("badge", (v) => v == null || v === "" ? "—" : badgeEl(v));
cells.set("time", (v) => h("time", { datetime: v || undefined, title: v || undefined, text: fmtTime(v) }));
cells.set("number", (v) => v == null ? "—" : typeof v === "number" ? v.toLocaleString() : String(v));
cells.set("tokens", (v) => fmtTokens(v));
cells.set("ratio", (v) => {
  if (typeof v !== "number") return "—";
  const tone = v >= 0.9 ? "danger" : v >= 0.75 ? "warning" : "success";
  return h("span", { class: "meter" }, h("i", {}, h("b", { "data-tone": tone, style: { width: Math.min(100, v * 100).toFixed(0) + "%" } })), `${Math.round(v * 100)}%`);
});
const cell = (kind, v, row) => (cells.get(kind) || cells.get("text"))(v, row);

// ---------------------------------------------------------------- views
// What a row, an item or a card offers, for the "act" key (its first action).
const ACTS = new WeakMap();
const remember = (el, actions, ctx) => { if (actions && actions.length) { ACTS.set(el, { actions, ctx }); el.dataset.acts = "1"; } };
const emptyEl = (text) => kb("ui:empty-state", { title: text || T.nothing });
const filtered = (list, q, text) => (q ? list.filter((x) => text(x).toLowerCase().includes(q.toLowerCase())) : list);

views.set("table", (el, v, ctx) => {
  if (!v.rows.length) return el.append(emptyEl(v.empty));
  let rows = filtered(v.rows.slice(), ctx.query, (r) => Object.values(r.cells).map(plain).join(" "));
  if (ctx.sort) {
    const { key, dir } = ctx.sort;
    rows.sort((a, b) => { const x = a.cells[key], y = b.cells[key]; const c = typeof x === "number" && typeof y === "number" ? x - y : plain(x).localeCompare(plain(y)); return dir * c; });
  }
  if (!rows.length) return el.append(emptyEl());
  const hasActs = rows.some((r) => r.actions && r.actions.length);
  const right = (c) => ["number", "tokens", "ratio"].includes(c.kind);
  const cols = v.columns.map((c) => ({ key: c.key, label: c.label, align: right(c) ? "end" : "start", mono: c.kind === "code" }));
  if (hasActs) cols.push({ key: "__acts", label: "", align: "end" });
  // The kit draws the table; cpt's cells, sorting, rows and actions are put in after.
  const table = kb("ui:table", { columns: cols, rows: rows.map(() => ({})) });
  table.querySelectorAll("thead th").forEach((th, i) => {
    const c = v.columns[i];
    if (!c) return;
    th.setAttribute("aria-sort", ctx.sort?.key === c.key ? (ctx.sort.dir > 0 ? "ascending" : "descending") : "none");
    th.classList.add("sortable");
    th.tabIndex = 0;
    const sort = () => { ctx.sort = ctx.sort?.key === c.key ? { key: c.key, dir: -ctx.sort.dir } : { key: c.key, dir: 1 }; ctx.rerender(); };
    th.addEventListener("click", sort);
    th.addEventListener("keydown", (e) => { if (e.key === "Enter") sort(); });
  });
  table.querySelectorAll("tbody tr").forEach((tr, i) => {
    const r = rows[i];
    if (r.tone) tr.dataset.tone = r.tone;
    tr.tabIndex = 0;
    tr.classList.add("clickable");
    tr.addEventListener("click", (e) => { if (!e.target.closest("button, a")) openDetail(r, v.columns, ctx); });
    tr.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target === tr) openDetail(r, v.columns, ctx); });
    remember(tr, r.actions, ctx);
    tr.querySelectorAll("td").forEach((td, j) => {
      const c = v.columns[j];
      if (c) { const x = r.cells[c.key]; td.replaceChildren(cell(c.kind, x, r)); if (plain(x)) td.title = plain(x); }
      else td.replaceChildren(firstAction(r.actions, ctx) || "");
    });
  });
  el.append(table);
});

views.set("tiles", (el, v) => {
  el.append(h("div", { class: "tiles" }, v.tiles.map((t) => {
    const metric = kb("ui:metric", { label: t.label, value: t.value == null ? "—" : t.value, description: t.hint || undefined, tone: TONE[t.tone] || undefined });
    const title = [t.label, t.value].filter((x) => x != null).join(": ");
    // A tile goes where its action says, or to the panel it counts when that is on this page.
    const here = t.panel ? S.frames.findIndex((f) => f.spec.use === t.panel) : -1;
    const go = t.go ? () => doAction(t.go) : here >= 0 ? () => setFocus(here) : null;
    return go ? h("button", { type: "button", class: "tile", title, "data-tone": t.tone, onclick: go }, metric) : h("div", { class: "tile", title, "data-tone": t.tone }, metric);
  })));
});

// ui:list with cpt's items: a title that opens it, its first action, its tone.
function kitList(items, variant, title, meta, open, act) {
  const list = kb("ui:list", {
    variant,
    items: items.map((x, i) => ({ title: title(x), meta: meta(x) || undefined, action: { id: "open", payload: { i } },
      actions: act && act(x) ? [{ label: act(x).label, action: { id: "act", payload: { i } }, variant: act(x).kind === "person" ? "primary" : "secondary" }] : undefined })),
    onAction: (a) => { const x = items[a.payload?.i]; if (!x) return; if (a.id === "open") open(x); else if (a.id === "act") doAction(act(x)); },
  });
  list.querySelectorAll(".kb-list__item").forEach((li, i) => { if (items[i]?.tone) li.dataset.tone = items[i].tone; if (items[i]?.pending) li.dataset.pending = "true"; if (act && act(items[i])) remember(li, [act(items[i])], null); });
  return list;
}
const firstOf = (actions) => (actions || []).find((x) => x.kind === "person") || (actions || []).find((x) => x.kind !== "copy");

views.set("list", (el, v, ctx) => {
  const items = filtered(v.items, ctx.query, (i) => `${i.title} ${i.subtitle || ""} ${(i.badges || []).join(" ")}`);
  if (!items.length) return el.append(emptyEl(v.empty));
  el.append(kitList(items, "plain", (i) => i.title, (i) => [...(i.badges || []), i.subtitle].filter(Boolean).join(" · "), (i) => openItem(i, ctx), (i) => firstOf(i.actions)));
});

views.set("timeline", (el, v, ctx) => {
  const ev = filtered(v.events, ctx.query, (e) => `${e.title} ${e.body || ""}`);
  if (!ev.length) return el.append(emptyEl(v.empty));
  el.append(kitList(ev, "timeline", (e) => e.title, (e) => [fmtTime(e.time), e.body].filter(Boolean).join(" — "), openEvent));
});
// Cards in lanes (a desk's threads by state): each lane its count and tone, each card its
// title, badges, a line of its last report and its first action; a card opens in the drawer.
views.set("board", (el, v, ctx) => {
  const lanes = v.lanes.map((l) => ({ ...l, items: filtered(l.items || [], ctx.query, (i) => `${i.title} ${i.subtitle || ""} ${(i.badges || []).join(" ")}`) }));
  if (!lanes.some((l) => l.items.length)) return el.append(emptyEl(v.empty));
  el.append(h("div", { class: "board", role: "list" }, lanes.map((l) =>
    h("section", { class: "lane", "data-tone": l.tone || undefined, role: "listitem", "aria-label": `${l.title} ${l.items.length}` },
      h("div", { class: "lane-head" }, h("span", { class: "lane-dot", "aria-hidden": "true" }), h("span", { text: l.title }), h("span", { class: "count", text: String(l.items.length) })),
      h("div", { class: "lane-cards" }, l.items.map((i) => {
        const a = firstOf(i.actions);
        const card = h("article", { class: "card", tabindex: 0, "data-tone": i.tone || undefined },
          h("div", { class: "card-title", text: i.title }),
          i.badges?.length ? h("div", { class: "card-badges" }, i.badges.map((b) => badgeEl(b))) : null,
          i.subtitle ? h("div", { class: "card-sub", text: i.subtitle }) : null,
          a ? h("div", { class: "card-acts" }, btn(a.label, a.tone === "bad" ? "danger" : "secondary", () => doAction(a, ctx), { small: true })) : null);
        card.addEventListener("click", (e) => { if (!e.target.closest("button, a")) openItem(i, ctx); });
        card.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target === card) openItem(i, ctx); });
        remember(card, i.actions, ctx);
        return card;
      }))))));
});

// Things at a time: a month, a week, or the days ahead. Whole days are "YYYY-MM-DD"
// (that day where the person is); times carry their zone and are shown in the person's.
const pad2 = (n) => String(n).padStart(2, "0");
const dayKey = (d) => `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
const localOf = (t) => (t && t.length === 10 ? new Date(`${t}T00:00:00`) : new Date(t));
const entryDay = (e) => (e.start.length === 10 ? e.start : dayKey(localOf(e.start)));
const entryTime = (e) => (e.start.length === 10 ? "" : localOf(e.start).toLocaleTimeString(S.desc?.config.locale === "en" ? "en" : "ja", { hour: "2-digit", minute: "2-digit" }));
function entryDays(e) {
  // Every day it covers (an end on another day spans them).
  const first = localOf(e.start), days = [entryDay(e)];
  if (!e.end) return days;
  const last = localOf(e.end);
  const d = new Date(first.getFullYear(), first.getMonth(), first.getDate() + 1);
  const stop = e.end.length === 10 ? last : new Date(last.getTime() - 1);
  for (let i = 0; d <= stop && i < 62; i++, d.setDate(d.getDate() + 1)) days.push(dayKey(d));
  return days;
}
const WEEKDAYS = { ja: ["月", "火", "水", "木", "金", "土", "日"], en: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] };
const mondayOf = (d) => { const x = new Date(d.getFullYear(), d.getMonth(), d.getDate()); x.setDate(x.getDate() - ((x.getDay() + 6) % 7)); return x; };

views.set("calendar", (el, v, ctx) => {
  const entries = filtered(v.entries, ctx.query, (e) => `${e.title} ${e.subtitle || ""} ${(e.badges || []).join(" ")}`);
  const byDay = new Map();
  for (const e of entries) for (const d of entryDays(e)) { if (!byDay.has(d)) byDay.set(d, []); byDay.get(d).push(e); }
  ctx.cal = ctx.cal || { mode: ctx.frame.spec.span >= 8 ? "month" : "list", at: new Date() };
  const c = ctx.cal, today = dayKey(new Date()), loc = S.desc?.config.locale === "en" ? "en" : "ja";
  const chip = (e) => h("button", { type: "button", class: "cal-chip", "data-tone": e.tone, "data-pending": e.pending ? "true" : undefined, title: `${entryTime(e)} ${e.title}`.trim(), onclick: () => openEntry(e, ctx) },
    entryTime(e) ? h("span", { class: "cal-time", text: entryTime(e) }) : null, e.title);
  const move = (n) => { const a = c.at; c.at = c.mode === "month" ? new Date(a.getFullYear(), a.getMonth() + n, 1) : new Date(a.getFullYear(), a.getMonth(), a.getDate() + 7 * n); ctx.rerender(); };
  const label = c.mode === "month" ? c.at.toLocaleDateString(loc, { year: "numeric", month: "long" })
    : c.mode === "week" ? ((m) => `${m.toLocaleDateString(loc, { month: "short", day: "numeric" })} – ${new Date(m.getFullYear(), m.getMonth(), m.getDate() + 6).toLocaleDateString(loc, { month: "short", day: "numeric" })}`)(mondayOf(c.at)) : T.ahead;
  const bar = h("div", { class: "cal-bar" },
    field("ui:segmented", { label: T.view, hide_label: true, value: c.mode, options: opts(["month", "week", "list"], [T.month, T.week, T.listView]) }, (m) => { c.mode = m; ctx.rerender(); }).el,
    c.mode === "list" ? null : h("div", { class: "row" }, btn("‹", "ghost", () => move(-1), { small: true, "aria-label": T.prev }), btn(T.today, "secondary", () => { c.at = new Date(); ctx.rerender(); }, { small: true }), btn("›", "ghost", () => move(1), { small: true, "aria-label": T.next })),
    h("strong", { class: "cal-label", text: label }));
  el.append(bar);
  const cell = (d, inMonth, many) => {
    const k = dayKey(d), list = byDay.get(k) || [];
    const shown = list.slice(0, many), more = list.length - shown.length;
    return h("div", { class: "cal-day", "data-today": String(k === today), "data-out": String(!inMonth), "data-dow": String(d.getDay()) },
      h("button", { type: "button", class: "cal-date", "aria-label": d.toLocaleDateString(loc, { dateStyle: "full" }), onclick: () => openDay(k, list, ctx) }, String(d.getDate())),
      shown.map(chip), more > 0 ? h("button", { type: "button", class: "cal-more", onclick: () => openDay(k, list, ctx) }, `+${more}`) : null);
  };
  const head = h("div", { class: "cal-head" }, WEEKDAYS[loc].map((w) => h("div", { text: w })));
  if (c.mode === "month") {
    const first = new Date(c.at.getFullYear(), c.at.getMonth(), 1), start = mondayOf(first);
    const days = []; for (let i = 0; i < 42; i++) days.push(new Date(start.getFullYear(), start.getMonth(), start.getDate() + i));
    const weeks = days[35].getMonth() !== first.getMonth() ? days.slice(0, 35) : days;
    el.append(h("div", { class: "cal" }, head, h("div", { class: "cal-grid" }, weeks.map((d) => cell(d, d.getMonth() === first.getMonth(), 3)))));
  } else if (c.mode === "week") {
    const start = mondayOf(c.at);
    el.append(h("div", { class: "cal week" }, head, h("div", { class: "cal-grid" }, [0, 1, 2, 3, 4, 5, 6].map((i) => cell(new Date(start.getFullYear(), start.getMonth(), start.getDate() + i), true, 12)))));
  } else {
    // The days ahead (and what is overdue), by day.
    const keys = [...byDay.keys()].sort().filter((k) => k >= today || byDay.get(k).some((e) => e.tone === "bad"));
    if (!keys.length) return el.append(emptyEl(v.empty));
    el.append(h("div", { class: "cal-list" }, keys.map((k) => h("section", {},
      h("h3", { class: "cal-list-day", "data-today": String(k === today) }, localOf(k).toLocaleDateString(loc, { month: "short", day: "numeric", weekday: "short" })),
      kitList(byDay.get(k), "plain", (e) => `${entryTime(e) ? entryTime(e) + "  " : ""}${e.title}`, (e) => (e.badges || []).join(" · "), (e) => openEntry(e, ctx), (e) => firstOf(e.actions))))));
  }
});
function openEntry(e, ctx) {
  const when = (t) => (t ? (t.length === 10 ? localOf(t).toLocaleDateString() : localOf(t).toLocaleString()) : "—");
  openDrawer(e.title, e.badges?.length ? h("div", { class: "row" }, e.badges.map((b, i) => badgeEl(b, i === 0 && e.tone === "bad" ? "danger" : undefined))) : null,
    kvEl([[T.when, when(e.start)], ...(e.end ? [[T.ends, when(e.end)]] : []), ...(e.subtitle ? [[T.noteWord, e.subtitle]] : [])]),
    actionsBlock(e.actions, ctx), rawBlock(e.detail));
}
function openDay(k, list, ctx) {
  openDrawer(localOf(k).toLocaleDateString(S.desc?.config.locale === "en" ? "en" : "ja", { dateStyle: "full" }),
    list.length ? kitList(list, "plain", (e) => `${entryTime(e) ? entryTime(e) + "  " : ""}${e.title}`, (e) => (e.badges || []).join(" · "), (e) => openEntry(e, ctx), (e) => firstOf(e.actions)) : emptyEl());
}

views.set("text", (el, v) => el.append(h("div", { class: "textview" }, kb("ui:text", { text: v.text }))));
views.set("error", (el, v) => el.append(kb("ui:callout", { tone: "danger", title: v.message, body: v.hint || undefined })));
// A panel's own A2UI components: an action {id: "cpt.action", payload: {index}} runs its actions[index].
views.set("a2ui", (el, v, ctx) => {
  const box = h("div", { class: "a2ui" });
  renderA2UI(box, v.components || [], kitOptions((a) => {
    const act = a.id === "cpt.action" ? (ctx.frame.data?.actions || [])[a.payload?.index] : null;
    if (act) doAction(act, ctx);
  }));
  el.append(box);
});

function firstAction(actions, ctx) {
  const a = firstOf(actions);
  return a ? btn(a.label, a.kind === "person" ? "primary" : "secondary", () => doAction(a, ctx), { small: true }) : null;
}

// ---------------------------------------------------------------- detail drawer
function openDrawer(title, ...body) {
  $("drawer-title").textContent = title;
  $("drawer-body").replaceChildren(...body.flat().filter(Boolean));
  $("drawer").classList.add("open"); $("drawer").setAttribute("aria-hidden", "false"); $("scrim").hidden = false;
  $("drawer-close").focus();
}
function closeDrawer() { $("drawer").classList.remove("open"); $("drawer").setAttribute("aria-hidden", "true"); $("scrim").hidden = true; }
function actionsBlock(actions, ctx) {
  if (!actions || !actions.length) return null;
  return kb("ui:section", { title: T.actions }, h("div", { class: "row" }, actions.map((a, i) => btn(a.label, a.tone === "bad" ? "danger" : i === 0 ? "primary" : "secondary", () => doAction(a, ctx)))));
}
const rawBlock = (detail) => detail == null ? null : kb("ui:disclosure", { summary: T.raw }, kb("ui:code", { code: JSON.stringify(detail, null, 2), language: "json" }));
// Label and value pairs, the value drawn as its cell kind.
function kvEl(pairs) {
  const el = kb("ui:kv", { items: pairs.map(([label]) => ({ label, value: "" })) });
  const dds = el.querySelectorAll("dd");
  pairs.forEach(([, node], i) => dds[i] && dds[i].replaceChildren(node));
  return el;
}
function openDetail(r, columns, ctx) {
  openDrawer(String(r.cells[columns.find((c) => c.kind === "text")?.key] ?? r.key),
    kvEl(columns.map((c) => [c.label, cell(c.kind, r.cells[c.key], r)])), actionsBlock(r.actions, ctx), rawBlock(r.detail));
}
function openItem(i, ctx) {
  openDrawer(i.title, i.badges?.length ? h("div", { class: "row" }, i.badges.map((b) => badgeEl(b))) : null,
    i.subtitle ? kb("ui:text", { text: i.subtitle, variant: "muted" }) : null, actionsBlock(i.actions, ctx), rawBlock(i.detail));
}
function openEvent(e) {
  openDrawer(e.title, kvEl([["time", h("time", { datetime: e.time, text: e.time })], ...(e.body ? [["·", e.body]] : [])]), rawBlock(e.detail));
}

// ---------------------------------------------------------------- modal
function modal(title, body, buttons, wide) {
  const d = $("modal");
  d.classList.toggle("wide", !!wide);
  return new Promise((resolve) => {
    const foot = h("div", { class: "m-foot" }, buttons.map((b) => btn(b.label, b.variant || "secondary", () => { const v = b.value ? b.value() : b.result; if (v !== undefined) { d.close(); resolve(v); } })));
    d.replaceChildren(h("div", { class: "m-head" }, h("h2", { text: title }), h("button", { type: "button", class: "icon", "aria-label": T.close, onclick: () => d.close() }, "✕")), h("div", { class: "m-body" }, body), foot);
    d.onclose = () => resolve(null);
    d.showModal();
    const f = d.querySelector(".m-body input, .m-body textarea, .m-body select, .m-foot .kb-btn--primary"); if (f) f.focus();
  });
}
const callout = (tone, title, body) => kb("ui:callout", { tone, title, body: body || undefined });

// ---------------------------------------------------------------- actions
function toast(text, tone) {
  const t = h("div", { class: "toast", "data-tone": tone, role: tone === "bad" ? "alert" : undefined, text });
  $("toasts").append(t); setTimeout(() => t.remove(), tone === "bad" ? 7000 : 3500);
}
async function post(action, input) {
  // An action can take a while (a desk's coordinator answers in tens of seconds): past a
  // moment, say that it is under way until it is done.
  let wait = null;
  const timer = setTimeout(() => { wait = h("div", { class: "toast", "data-tone": "info", role: "status", text: `${T.working}: ${action.label || ""}…` }); $("toasts").append(wait); }, 600);
  try { return await api("POST", "/api/act", { action, input }); } catch (e) { toast(e.message, "bad"); return null; } finally { clearTimeout(timer); if (wait) wait.remove(); }
}
async function doAction(a, ctx) {
  switch (a.kind) {
    case "copy":
      try { await navigator.clipboard.writeText(a.text); toast(`${T.copied}: ${a.text}`); } catch { await modal(a.label, kb("ui:code", { code: a.text }), [{ label: T.close, result: true }]); }
      return;
    case "go":
      closeDrawer();
      if (a.layout.startsWith("settings:")) return openSettings(a.layout.slice(9), a.filter && a.filter.file);
      if (a.filter && a.filter.compartment) S.compartment = a.filter.compartment;
      showLayout(a.layout); return;
    case "review":
      closeDrawer();
      return openReview(a.compartment, a.work);
    case "person": {
      const v = await personForm(a);
      if (!v) return;
      const r = await post(a, v);
      if (r) { toast(`${T.done}: ${r.done}`); closeDrawer(); refreshAll(); }
      return;
    }
    case "program": {
      const v = (a.fields && a.fields.length) || a.confirm ? await personForm(a) : {};
      if (!v) return;
      const r = await post(a, v);
      if (!r) return;
      const bad = typeof r.message === "string" && /^(できませんでした|Not done)/.test(r.message);
      toast(r.message || `${T.done}: ${a.label}`, bad ? "bad" : undefined);
      closeDrawer();
      const f = ctx && ctx.frame;
      if (f && r.panel && S.frames[f.index] === f) { f.data = r.panel; renderFrame(f); }
      refreshAll();
      return;
    }
    case "terminal": {
      const r = await post(a);
      if (r) { toast(T.opened); if (r.script) openDrawer(a.label, kb("ui:code", { title: T.terminalCmd, code: r.script, language: "sh" })); }
      return;
    }
    case "cpt": {
      const reason = field("ui:text-field", { label: a.ask || T.reason, required: true });
      const body = [a.confirm ? callout("warning", a.confirm) : null, reason.el];
      const v = await modal(a.label, body, [{ label: T.cancel, result: null, variant: "ghost" }, { label: a.label, variant: "danger", value: () => reason.get().trim() || (reason.input?.focus(), undefined) }]);
      if (v) { const r = await post(a, { reason: v }); if (r) { toast(r.done); refreshAll(); } }
      return;
    }
    case "answer": {
      const choice = a.options && a.options.length ? field("ui:segmented", { label: T.answer, options: opts(a.options) }) : null;
      const note = field("ui:text-field", { label: T.note });
      const text = field("ui:textarea", { label: T.answer, rows: 6 });
      const body = choice ? [choice.el, note.el] : [text.el];
      const v = await modal(a.label, body, [{ label: T.cancel, result: null, variant: "ghost" }, { label: T.ok, variant: "primary",
        value: () => choice ? (choice.get() ? { word: choice.get(), note: note.get() } : undefined) : (text.get().trim() ? { word: text.get(), note: "" } : undefined) }]);
      if (v) { const r = await post(a, v); if (r) { toast(r.done); closeDrawer(); refreshAll(); } }
      return;
    }
  }
}

// ---------------------------------------------------------------- review of a Work's artifact
// The artifact's lines: correct one in place, select text and comment on it, Save. Saving
// writes one new review round (the console checks it again: the person's, the artifact as
// read). The rendered page (beside the artifact) is shown in a sandboxed frame, read only.
const RVW = {
  ja: { title: "レビュー", comment: "選んだ文にコメント", whole: "（行全体）", note: "コメント", save: "レビューを保存（新しい回）", saved: "保存しました：第{n}回",
    rendered: "見た目を見る（HTML）", history: "これまでのレビュー", round: "回", at: "いつ", comments: "コメント", edits: "修正", answered: "対応", yes: "済", no: "未",
    none: "まだありません", viewOnly: "見るだけです（端末で cpt-console gui を起動すると保存できます）", pick: "直したい行の中で文を選んでから押してください", nothing: "コメントも修正もありません",
    note2: "差し戻しの理由（最新の回から）", hint: "行をクリックして直す・文を選んでコメント。保存すると新しい回として残り、前の回は上書きしません。" },
  en: { title: "Review", comment: "Comment on the selection", whole: "(whole line)", note: "Comment", save: "Save the review (a new round)", saved: "Saved: round {n}",
    rendered: "See the rendered page (HTML)", history: "Rounds so far", round: "Round", at: "At", comments: "Comments", edits: "Edits", answered: "Answered", yes: "yes", no: "no",
    none: "None yet", viewOnly: "View only (start cpt-console gui at a terminal to save)", pick: "Select text inside one line first", nothing: "No comment and no edit",
    note2: "Rework note (from the latest round)", hint: "Click a line to correct it, select text to comment. Saving keeps a new round; earlier rounds are never overwritten." },
};
async function openReview(c, w) {
  const R = RVW[S.desc?.config.locale === "en" ? "en" : "ja"];
  const q = `compartment=${encodeURIComponent(c)}&work=${encodeURIComponent(w)}`;
  let v;
  try { v = await api("GET", `/api/review?${q}`); } catch (e) { toast(e.message, "bad"); return; }
  const edits = new Map();
  const comments = [];
  const blocks = h("div", { class: "rv-blocks" });
  const cmts = h("ol", { class: "rv-comments" });
  const drawComments = () => cmts.replaceChildren(...comments.map((x, i) => h("li", {},
    h("q", { text: x.quote || R.whole }), " — ", x.note, " ", btn(T.remove, "ghost", () => { comments.splice(i, 1); drawComments(); }, { small: true }))));
  for (const b of v.blocks) {
    if (b.kind === "meta") { blocks.append(h("div", { class: "rv-meta", text: b.prefix })); continue; }
    const el = h("div", { class: `rv-b rv-${b.kind}`, "data-line": String(b.line), spellcheck: "false", text: b.text });
    if (v.can_save) {
      el.contentEditable = "plaintext-only";
      if (el.contentEditable !== "plaintext-only") el.contentEditable = "true";
      el.addEventListener("keydown", (e) => { if (e.key === "Enter") e.preventDefault(); });
      el.addEventListener("input", () => {
        const t = el.textContent.replace(/\s*\n\s*/g, " ");
        if (t === b.text) edits.delete(b.line); else edits.set(b.line, t);
        el.classList.toggle("rv-edited", edits.has(b.line));
      });
    }
    blocks.append(el);
  }
  // The selection, taken before the button takes the focus (a click), else when the button
  // is pressed (the keyboard); used once.
  let picked = null;
  const take = () => {
    const sel = window.getSelection();
    const of = (n) => (n && (n.nodeType === 1 ? n : n.parentElement))?.closest?.(".rv-b");
    const a = sel && of(sel.anchorNode), f = sel && of(sel.focusNode);
    picked = a && a === f && blocks.contains(a) ? { line: Number(a.dataset.line), quote: sel.toString().trim(), el: a } : null;
  };
  const commentBtn = btn(R.comment, "secondary", async () => {
    if (!picked) take();
    const p = picked;
    picked = null;
    if (!p) { toast(R.pick, "warn"); return; }
    const note = field("ui:textarea", { label: R.note, rows: 3, required: true });
    const text = await modalStack(R.comment, [h("blockquote", { class: "rv-quote", text: p.quote || R.whole }), note.el], () => note.get().trim() || undefined);
    if (!text) return;
    comments.push({ line: p.line, quote: p.quote, note: text });
    p.el.classList.add("rv-commented");
    drawComments();
  }, { small: true });
  commentBtn.addEventListener("mousedown", take);
  const frame = h("div", { class: "rv-frame-box" });
  const renderedBtn = v.rendered ? btn(R.rendered, "ghost", async () => {
    try {
      const f = await api("POST", "/api/review/frame", { compartment: c, work: w });
      frame.replaceChildren(h("iframe", { class: "rv-frame", src: f.frame, sandbox: "", referrerpolicy: "no-referrer", title: v.rendered.path }));
    } catch (e) { toast(e.message, "bad"); }
  }, { small: true }) : null;
  const saveBtn = v.can_save ? btn(R.save, "primary", async () => {
    if (!comments.length && !edits.size) { toast(R.nothing, "warn"); return; }
    try {
      const r = await api("POST", "/api/review", { compartment: c, work: w, artifact_sha256: v.artifact_sha256,
        comments: comments.map(({ line, quote, note }) => ({ line, quote, note })), edits: [...edits].map(([line, text]) => ({ line, text })) });
      toast(R.saved.replace("{n}", r.round));
      $("modal").close();
      openReview(c, w);
    } catch (e) { toast(e.message, "bad"); }
  }) : null;
  const rows = (v.history.rounds || []).map((r) => h("tr", {}, h("td", { text: String(r.round) }), h("td", { text: r.at || "" }),
    h("td", { text: String(r.comments) }), h("td", { text: String(r.edits) }), h("td", {}, badgeEl(r.answered ? R.yes : R.no, r.answered ? "success" : "warning")),
    h("td", {}, h("code", { text: String(r.artifact_sha256 || "").slice(0, 12) }))));
  const history = kb("ui:section", { title: R.history }, rows.length
    ? h("table", { class: "rv-history" }, h("thead", {}, h("tr", {}, [R.round, R.at, R.comments, R.edits, R.answered, "sha256"].map((x) => h("th", { text: x })))), h("tbody", {}, rows))
    : kb("ui:text", { text: R.none, variant: "muted" }));
  const body = [
    h("div", { class: "row" }, h("code", { text: `${c} · ${v.artifact}` }), renderedBtn),
    v.can_save ? kb("ui:text", { text: R.hint, variant: "muted" }) : callout("info", R.viewOnly),
    frame,
    blocks,
    v.can_save ? h("div", { class: "row" }, commentBtn, saveBtn) : null,
    cmts,
    history,
    v.rework_note ? kb("ui:section", { title: R.note2 }, kb("ui:text", { text: v.rework_note })) : null,
    actionsBlock(v.actions, {}),
  ];
  await modal(`${R.title}: ${w}`, body, [{ label: T.close, result: true, variant: "ghost" }], true);
}
// A small question over the review (the review's dialog stays open beneath).
function modalStack(title, body, value) {
  const d = h("dialog", { class: "modal" });
  document.body.append(d);
  return new Promise((resolve) => {
    const done = (x) => { d.close(); d.remove(); resolve(x); };
    d.append(h("div", { class: "m-head" }, h("h2", { text: title })), h("div", { class: "m-body" }, body),
      h("div", { class: "m-foot" }, btn(T.cancel, "ghost", () => done(null)), btn(T.ok, "primary", () => { const x = value(); if (x !== undefined) done(x); })));
    d.addEventListener("cancel", () => done(null));
    d.showModal();
  });
}

// A date, and a time if one is given: "YYYY-MM-DD", or "YYYY-MM-DDThh:mm" with the zone of
// where the person is (cpt takes no time without its zone).
function dateTimeField(f, common) {
  let date = "", time = "";
  if (f.value) {
    if (f.value.length === 10) date = f.value;
    else { const d = new Date(f.value); if (!isNaN(d)) { date = dayKey(d); time = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`; } }
  }
  const d = field("ui:text-field", { ...common, value: date || undefined });
  if (d.input) d.input.type = "date";
  const t = field("ui:text-field", { label: T.timeOptional, value: time || undefined });
  if (t.input) t.input.type = "time";
  const zone = (dt) => { const m = -dt.getTimezoneOffset(); return `${m >= 0 ? "+" : "-"}${pad2(Math.floor(Math.abs(m) / 60))}:${pad2(Math.abs(m) % 60)}`; };
  return {
    el: h("div", { class: "row fields datetime" }, d.el, t.el),
    input: d.input,
    get: () => {
      const day = String(d.input?.value || d.get() || "").trim(), hm = String(t.input?.value || t.get() || "").trim();
      if (!day) return "";
      return hm ? `${day}T${hm}${zone(new Date(`${day}T${hm}`))}` : day;
    },
  };
}

// The form of a person's command: its fields, then what it does.
async function personForm(a) {
  const inputs = {};
  const body = [];
  if (a.confirm) body.push(callout(a.tone === "bad" ? "warning" : "info", a.confirm));
  for (const f of a.fields || []) {
    const common = { label: f.label, required: !!f.required, help: f.hint || undefined, value: f.value || undefined };
    let x;
    if (f.kind === "choice" && (f.options || []).length <= 5) x = field("ui:segmented", { ...common, options: opts(f.options) });
    else if (f.kind === "choice") x = field("ui:select", { ...common, options: opts(f.options) });
    else if (f.kind === "textarea") x = field("ui:textarea", { ...common, rows: 4 });
    else if (f.kind === "datetime") x = dateTimeField(f, common);
    else {
      x = field("ui:text-field", common);
      if (f.kind === "date" && x.input) x.input.type = "date";
      if (f.kind === "time" && x.input) x.input.type = "time";
    }
    inputs[f.name] = x;
    body.push(x.el);
  }
  const msg = h("div", { class: "fmsg", role: "alert" });
  body.push(msg);
  return modal(a.label, body, [{ label: T.cancel, result: null, variant: "ghost" }, { label: a.label, variant: a.tone === "bad" ? "danger" : "primary", value: () => {
    const out = {};
    for (const f of a.fields || []) {
      const v = String(inputs[f.name].get() ?? "").trim();
      if (f.required && !v) { msg.replaceChildren(callout("danger", `${f.label}: ${T.required}`)); inputs[f.name].input?.focus(); return undefined; }
      out[f.name] = v;
    }
    return out;
  } }]);
}

// ---------------------------------------------------------------- look
// A theme's colors set the kit's tokens.
const TOKEN = { bg: "canvas", surface: "surface", raised: "surface-sunken", fg: "text", muted: "text-muted", line: "border", accent: "accent", ok: "success-fg", warn: "warning-fg", bad: "danger-fg", info: "info-fg" };
const DEFAULT_ACCENT = "#2f6fed";
function applyLook() {
  const c = S.desc.config, look = c.look, root = document.documentElement;
  const name = S.themeOverride || look.theme;
  const custom = c.theme[name];
  const base = custom ? custom.base : name;
  if (base === "light" || base === "dark") root.dataset.theme = base; else delete root.dataset.theme;
  if (look.style && look.style !== "standard") root.dataset.kdsStyle = look.style; else delete root.dataset.kdsStyle;
  root.dataset.density = look.density;
  for (const t of Object.values(TOKEN)) root.style.removeProperty(`--kb-ui-${t}`);
  root.style.removeProperty("--kb-ui-accent-hover");
  if (look.accent && look.accent.toLowerCase() !== DEFAULT_ACCENT) {
    root.style.setProperty("--kb-ui-accent", look.accent);
    root.style.setProperty("--kb-ui-accent-hover", `color-mix(in srgb, ${look.accent} 85%, black)`);
  }
  if (custom) for (const [k, v] of Object.entries(custom.colors || {})) if (TOKEN[k]) root.style.setProperty(`--kb-ui-${TOKEN[k]}`, v);
  root.style.setProperty("--scale", String(look.font_scale));
  root.lang = c.locale;
  T = WORDS[c.locale] || WORDS.ja;
}
async function loadMessages() {
  const loc = S.desc?.config.locale === "en" ? "en" : "ja";
  try { MESSAGES = await (await fetch(`/ui/messages/${loc}.json`)).json(); } catch { MESSAGES = {}; }
}
function cycleTheme() {
  const names = ["auto", "light", "dark", ...Object.keys(S.desc.config.theme)];
  const cur = S.themeOverride || S.desc.config.look.theme;
  S.themeOverride = names[(names.indexOf(cur) + 1) % names.length];
  applyLook(); toast(`${T.theme}: ${S.themeOverride}`);
}

// ---------------------------------------------------------------- frame
function layoutNames() {
  const ls = Object.keys(S.desc.config.layout), order = S.desc.config.tabs || [];
  return [...order, ...ls].filter((l, i, a) => ls.includes(l) && a.indexOf(l) === i);
}
function drawChrome() {
  const c = S.desc.config;
  $("tabs").replaceChildren(...layoutNames().map((n) => h("button", { type: "button", class: "tab", role: "tab", "aria-selected": String(n === S.layout), onclick: () => showLayout(n) },
    c.layout[n].title || n, h("span", { class: "count", "data-layout": n, hidden: true }))));
  $("side-title").textContent = T.compartments;
  const comp = (name, label) => h("li", {}, h("button", { type: "button", "aria-current": String(S.compartment === name), onclick: () => { S.compartment = name; drawChrome(); loadLayout(); } }, h("span", { class: "dot" }), label));
  $("compartments").replaceChildren(comp(null, T.all), ...S.desc.compartments.map((x) => comp(x, x)));
  $("side-foot").textContent = S.desc.root;
  const p = $("problems");
  if (S.desc.problems.length) { p.hidden = false; p.replaceChildren(kb("ui:callout", { tone: "danger", title: T.problems, body: S.desc.problems.join("\n") })); } else p.hidden = true;
  $("btn-pause").setAttribute("aria-pressed", String(S.paused));
  $("btn-pause").title = S.paused ? T.resume : T.pause;
  setStatus();
}
function setStatus() {
  $("status").textContent = (S.paused ? T.paused : S.lastUpdate ? `${T.updated} ${S.lastUpdate.toLocaleTimeString()}` : "") + (S.live && !S.paused ? ` · ${T.live}` : "");
  $("status").title = S.live ? T.liveHint : "";
  const who = $("who");
  if (who && S.desc) {
    who.replaceChildren(badgeEl(S.desc.person ? T.acting : T.viewOnly, S.desc.person ? "success" : "neutral"));
    who.title = S.desc.person ? "" : T.viewOnlyHint;
  }
}

function showLayout(name) {
  if (!S.desc.config.layout[name]) return toast(`no layout ${name}`, "bad");
  S.layout = name; S.focus = -1;
  history.replaceState(null, "", `?layout=${encodeURIComponent(name)}${S.compartment ? "&compartment=" + encodeURIComponent(S.compartment) : ""}`);
  drawChrome(); loadLayout();
}

function loadLayout() {
  for (const t of S.timers) clearInterval(t);
  S.timers = [];
  const l = S.desc.config.layout[S.layout];
  const grid = $("grid");
  grid.style.setProperty("--cols", String(l.columns));
  S.frames = l.panel.map((spec, i) => makeFrame(spec, i));
  grid.replaceChildren(...S.frames.map((f) => f.el));
  S.frames.forEach((f) => loadPanel(f));
  S.frames.forEach((f) => { const sec = f.spec.refresh || S.desc.config.refresh.seconds; S.timers.push(setInterval(() => { if (!S.paused && !document.hidden) loadPanel(f); }, sec * 1000)); });
}

function makeFrame(spec, index) {
  const title = h("h2", { text: spec.title || (S.desc.panels.find((p) => p.name === spec.use)?.title ?? spec.use) });
  const count = h("span", { class: "count", hidden: true });
  const hint = h("span", { class: "hint" });
  const when = h("span", { class: "when" });
  const body = h("div", { class: "panel-body" }, kb("ui:skeleton", { lines: 3, shape: "table" }));
  const filter = h("input", { class: "filter kb-input", type: "search", placeholder: T.filter, "aria-label": T.filter, hidden: true });
  const refresh = h("button", { type: "button", class: "icon", "aria-label": T.refresh, title: T.refresh, text: "⟳" });
  const headActs = h("span", { class: "head-acts" });
  const el = h("section", { class: "panel", "aria-labelledby": `p${index}`, style: { "grid-column": `span ${Math.min(spec.span, S.desc.config.layout[S.layout].columns)}`, "grid-row": `span ${spec.rows}` } },
    h("div", { class: "panel-head" }, title, count, hint, headActs, when, refresh), filter, body);
  title.id = `p${index}`;
  const f = { spec, index, el, body, title, count, hint, when, filter, headActs, data: null, ctx: null };
  f.ctx = { query: "", sort: null, frame: f, rerender: () => renderFrame(f) };
  filter.addEventListener("input", () => { f.ctx.query = filter.value; renderFrame(f); });
  refresh.addEventListener("click", () => loadPanel(f));
  el.addEventListener("focusin", () => setFocus(index, false));
  return f;
}

async function loadPanel(f) {
  f.body.classList.add("loading");
  const q = `layout=${encodeURIComponent(S.layout)}&index=${f.index}${S.compartment ? "&compartment=" + encodeURIComponent(S.compartment) : ""}`;
  try {
    const r = await api("GET", `/api/panel?${q}`);
    if (S.frames[f.index] !== f) return; // the layout changed meanwhile
    f.data = r.panel;
  } catch (e) {
    f.data = { title: f.title.textContent, view: { type: "error", message: e.message } };
  }
  f.body.classList.remove("loading");
  S.lastUpdate = new Date(); setStatus();
  f.when.textContent = S.lastUpdate.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  renderFrame(f);
}

function renderFrame(f) {
  const p = f.data; if (!p) return;
  f.title.textContent = p.title || f.title.textContent;
  f.hint.textContent = p.hint || ""; f.hint.title = p.hint || "";
  if (p.badge != null) { f.count.hidden = false; f.count.textContent = String(p.badge); f.count.classList.toggle("hot", p.badge > 0); } else f.count.hidden = true;
  f.headActs.replaceChildren(...(p.actions || []).map((a) => btn(a.label, a.tone === "bad" ? "danger" : "ghost", () => doAction(a, f.ctx), { small: true })));
  const t = p.view.type;
  f.filter.hidden = !["table", "list", "timeline", "calendar", "board"].includes(t) || countOf(p.view) < 8;
  const scroll = f.body.scrollTop;
  f.body.replaceChildren();
  const draw = views.get(t);
  try {
    if (draw) draw(f.body, p.view, f.ctx);
    else f.body.append(kb("ui:code", { code: JSON.stringify(p.view, null, 2), language: "json" }));
  } catch (e) { f.body.replaceChildren(callout("danger", `view ${t}: ${e.message}`)); }
  f.body.scrollTop = scroll;
}
const countOf = (v) => v.lanes ? v.lanes.reduce((n, l) => n + (l.items || []).length, 0) : (v.rows || v.items || v.events || v.entries || []).length;
function rerenderAll() { for (const f of S.frames) renderFrame(f); }
function refreshAll() { for (const f of S.frames) loadPanel(f); }

// ---------------------------------------------------------------- live
// The server says when cpt's record changed, and in which compartments (GET /api/events,
// server-sent events read through fetch so the key goes in a header). The panels then read
// again at once, as on a refresh: the stream carries no content. Bursts are folded into one
// read; a panel still reading is read once more after it.
function reloadLive(v) {
  if (S.paused || document.hidden) { S.missed = true; return; }
  if (S.compartment && !v.all && v.compartments.length && !v.compartments.includes(S.compartment)) return;
  clearTimeout(S.liveTimer);
  S.liveTimer = setTimeout(() => {
    for (const f of S.frames) {
      if (f.reading) { f.again = true; continue; }
      f.reading = true;
      loadPanel(f).finally(() => { f.reading = false; if (f.again) { f.again = false; reloadLive({ all: true, compartments: [] }); } });
    }
  }, 300);
}
async function live() {
  for (let wait = 1000; ; ) {
    try {
      const r = await fetch("/api/events", { headers: { "X-Cpt-Console": KEY }, cache: "no-store" });
      if (!r.ok || !r.body) throw new Error(String(r.status));
      const rd = r.body.getReader();
      const dec = new TextDecoder();
      let buf = "";
      for (;;) {
        const { value, done } = await rd.read();
        if (done) break;
        buf += dec.decode(value, { stream: true });
        let i;
        while ((i = buf.indexOf("\n\n")) >= 0) {
          const chunk = buf.slice(0, i);
          buf = buf.slice(i + 2);
          const kind = (chunk.match(/^event: (.*)$/m) || [])[1];
          const data = chunk.split("\n").filter((l) => l.startsWith("data: ")).map((l) => l.slice(6)).join("");
          if (!kind || !data) continue;
          let v;
          try { v = JSON.parse(data); } catch { continue; }
          if (kind === "hello") { S.live = !!v.following; wait = 1000; setStatus(); }
          if (kind === "changed") { if (!S.live) { S.live = true; setStatus(); } reloadLive(v); }
        }
      }
    } catch { /* the console ended, or is restarting: try again */ }
    if (S.live) { S.live = false; setStatus(); }
    await new Promise((r) => setTimeout(r, wait));
    wait = Math.min(wait * 2, 30000);
  }
}

function setFocus(i, scroll = true) {
  S.focus = i;
  S.frames.forEach((f, j) => f.el.classList.toggle("focused", j === i));
  if (scroll && S.frames[i]) { S.frames[i].el.scrollIntoView({ block: "nearest", behavior: "smooth" }); S.frames[i].el.querySelector("tbody tr, .card, .kb-list__title, button.tile")?.focus(); }
}

// Up and down move between the rows or cards of a panel (the inbox is worked from the keys:
// j/k between panels, arrows within one, a for the first action, Enter to open).
document.addEventListener("keydown", (e) => {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
  const at = document.activeElement;
  if (!at || !at.matches("tbody tr.clickable, .card")) return;
  const panel = at.closest(".panel");
  const all = [...panel.querySelectorAll("tbody tr.clickable, .card")];
  const next = all[all.indexOf(at) + (e.key === "ArrowDown" ? 1 : -1)];
  if (next) { e.preventDefault(); next.focus(); next.scrollIntoView({ block: "nearest" }); }
});

// ---------------------------------------------------------------- commands & keys
function commands() {
  const list = [];
  for (const n of layoutNames()) list.push({ label: `${T.switchTo}: ${S.desc.config.layout[n].title || n}`, run: () => showLayout(n), cmd: `layout ${n}` });
  list.push({ label: `${T.compartmentFilter}: ${T.all}`, run: () => { S.compartment = null; drawChrome(); loadLayout(); } });
  for (const c of S.desc.compartments) list.push({ label: `${T.compartmentFilter}: ${c}`, run: () => { S.compartment = c; drawChrome(); loadLayout(); } });
  list.push({ label: T.refresh, run: refreshAll, cmd: "refresh" }, { label: S.paused ? T.resume : T.pause, run: togglePause, cmd: "pause" },
    { label: T.theme, run: cycleTheme, cmd: "theme" }, { label: T.settings, run: () => openSettings(), cmd: "settings" }, { label: T.help, run: showHelp, cmd: "help" });
  for (const t of SETTING_TABS) list.push({ label: `${T.settings}: ${T[t]}`, run: () => openSettings(t) });
  const keyOf = Object.fromEntries(Object.entries(S.desc.config.keys).map(([k, v]) => [v, k]));
  for (const x of list) x.key = x.cmd ? keyOf[x.cmd] : undefined;
  return list;
}
function run(cmd) {
  const [c, arg] = cmd.split(/\s+/);
  switch (c) {
    case "layout": return showLayout(arg);
    case "refresh": return refreshAll();
    case "pause": return togglePause();
    case "search": { const f = S.frames[Math.max(0, S.focus)]; if (f) { f.filter.hidden = false; f.filter.focus(); } return; }
    case "palette": return openPalette();
    case "help": return showHelp();
    case "settings": return openSettings();
    case "theme": return cycleTheme();
    case "compartment": S.compartment = arg || null; drawChrome(); return loadLayout();
    case "focus-next": return setFocus(Math.min(S.frames.length - 1, S.focus + 1));
    case "focus-prev": return setFocus(Math.max(0, S.focus - 1));
    case "drawer-close": return closeDrawer();
    case "act": {
      const el = document.activeElement && document.activeElement.closest("[data-acts]");
      const x = el && ACTS.get(el);
      const first = x && firstOf(x.actions);
      if (first) return doAction(first, x.ctx || S.frames[S.focus]?.ctx);
      return toast(T.noAct);
    }
  }
}
function togglePause() { S.paused = !S.paused; drawChrome(); if (!S.paused) refreshAll(); }

function openPalette() {
  const all = commands();
  let sel = 0, shown = all;
  const input = h("input", { type: "text", class: "kb-input", placeholder: T.searchCmd, "aria-label": T.palette });
  const ul = h("ul", { role: "listbox" });
  const draw = () => { ul.replaceChildren(...shown.map((c, i) => h("li", { role: "option", "aria-selected": String(i === sel), onclick: () => pick(i) }, c.label, c.key ? h("kbd", { text: c.key }) : null))); };
  const d = $("modal");
  d.classList.remove("wide");
  const pick = (i) => { const c = shown[i]; d.close(); if (c) c.run(); };
  input.addEventListener("input", () => { const q = input.value.toLowerCase(); shown = all.filter((c) => c.label.toLowerCase().includes(q)); sel = 0; draw(); });
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown") { sel = Math.min(shown.length - 1, sel + 1); draw(); e.preventDefault(); }
    else if (e.key === "ArrowUp") { sel = Math.max(0, sel - 1); draw(); e.preventDefault(); }
    else if (e.key === "Enter") { pick(sel); e.preventDefault(); }
  });
  d.replaceChildren(h("div", { class: "palette" }, input, ul)); draw(); d.showModal(); input.focus();
}

const keysTable = (keys) => kb("ui:table", { columns: [{ key: "k", label: T.kbd, mono: true }, { key: "c", label: T.cmd }], rows: Object.entries(keys).map(([k, c]) => ({ k, c })) });
function showHelp() { modal(T.help, keysTable(S.desc.config.keys), [{ label: T.close, result: true }]); }

function keyName(e) {
  let k = e.key === " " ? "space" : e.key.toLowerCase();
  if (e.key === "?") k = "?";
  const mods = [e.ctrlKey && "ctrl", e.metaKey && "meta", e.altKey && "alt"].filter(Boolean);
  return [...mods, k].join("+");
}
let seq = [], seqTimer = null;
document.addEventListener("keydown", (e) => {
  if ($("modal").open) return;
  if (e.target.closest("input, textarea, select, [contenteditable]")) { if (e.key === "Escape") e.target.blur(); return; }
  let k = keyName(e);
  if (k === "meta+k") k = "ctrl+k";
  seq.push(k); clearTimeout(seqTimer); seqTimer = setTimeout(() => { seq = []; }, 1000);
  const keys = S.desc?.config.keys || {};
  const typed = seq.join(" ");
  if (keys[typed]) { e.preventDefault(); seq = []; run(keys[typed]); return; }
  if (!Object.keys(keys).some((x) => x.startsWith(typed + " "))) seq = [];
});

// ---------------------------------------------------------------- settings
async function setValue(key, value) {
  try {
    const r = await api("POST", "/api/settings/value", { key, value });
    if (!r.saved) { toast(`${T.notSaved}: ${r.problems.join("; ")}`, "bad"); return false; }
    await reload(); toast(T.saved); return true;
  } catch (e) { toast(e.message, "bad"); return false; }
}
async function reload() { const loc = S.desc?.config.locale; S.desc = await api("GET", "/api/console"); if (S.desc.config.locale !== loc) await loadMessages(); applyLook(); if (!S.desc.config.layout[S.layout]) S.layout = S.desc.config.start; drawChrome(); loadLayout(); }

const SETTING_TABS = ["look", "layouts", "llms", "compartments2", "operator", "keys", "file", "ext"];
const STYLES = ["standard", "editorial", "midnight-signal", "graphite-executive", "aurora", "paper-minimal"];
// A settings row: its label (and description), then its control.
const row = (label, control, description, stacked) => kb("ui:setting-row", { label, description: description || undefined, layout: stacked ? "stacked" : undefined }, control);
const group = (title, description, ...rows) => kb("ui:settings-group", { title, description: description || undefined }, ...rows);

function openSettings(tab = "look", file) {
  const c = S.desc.config;
  const body = h("div", { class: "settings" });
  const again = () => { $("modal").open && $("modal").close(); openSettings(tab, file); };
  const nav = h("nav", { class: "settings-nav", "aria-label": T.settings }, SETTING_TABS.map((t) => h("button", { type: "button", "aria-current": t === tab ? "page" : undefined, onclick: () => { $("modal").close(); openSettings(t); } }, T[t])));
  const pane = h("div", { class: "settings-pane" });
  body.append(nav, pane);
  const set = (key, then) => (v) => setValue(key, v).then((ok) => { if (ok && then) then(); });
  if (tab === "look") {
    const themes = ["auto", "light", "dark", ...Object.keys(c.theme)];
    const seg = (name, values, current, labels, after) => field(values.length <= 5 ? "ui:segmented" : "ui:select", { label: name, hide_label: true, value: current, options: opts(values, labels) }, set(after.key, after.then)).el;
    const accent = h("input", { type: "color", class: "color", value: c.look.accent, "aria-label": T.accent, onchange: (e) => setValue("look.accent", e.target.value) });
    const scale = field("ui:slider", { label: T.scale, hide_label: true, min: 0.75, max: 1.5, step: 0.05, value: c.look.font_scale }, (v) => setValue("look.font_scale", Number(v)));
    const secs = field("ui:text-field", { label: T.seconds, hide_label: true, type: "number", min: 2, max: 3600, value: c.refresh.seconds });
    secs.input?.addEventListener("change", () => setValue("refresh.seconds", Number(secs.get())));
    pane.append(
      group(T.look, null,
        row(T.theme, seg(T.theme, themes, c.look.theme, null, { key: "look.theme", then: () => { S.themeOverride = null; again(); } })),
        row(T.style, seg(T.style, STYLES, c.look.style || "standard", null, { key: "look.style", then: again }), T.styleHint),
        row(T.density, seg(T.density, ["comfortable", "compact"], c.look.density, [T.comfortable, T.compact], { key: "look.density", then: again })),
        row(T.accent, accent, T.accentHint),
        row(`${T.scale} (${c.look.font_scale})`, scale.el)),
      group(T.behaviour, null,
        row(T.locale, seg(T.locale, ["ja", "en"], c.locale, ["日本語", "English"], { key: "locale", then: again })),
        row(T.seconds, secs.el),
        row(T.start, field("ui:select", { label: T.start, hide_label: true, value: c.start, options: Object.keys(c.layout).map((n) => ({ value: n, label: c.layout[n].title || n })) }, set("start")).el),
        row(T.surface, kb("ui:text", { text: S.desc.surface || T.noSurface, variant: "muted" }))));
  } else if (tab === "layouts") {
    pane.append(layoutEditor());
  } else if (tab === "operator") {
    pane.append(operatorEditor(file));
  } else if (tab === "llms") {
    pane.append(llmEditor());
  } else if (tab === "compartments2") {
    pane.append(compartmentEditor(file));
  } else if (tab === "keys") {
    pane.append(group(T.keys, `[keys] — ${S.desc.commands.join(", ")}`, keysTable(c.keys)));
  } else if (tab === "file") {
    const ta = field("ui:textarea", { label: T.file, hide_label: true, rows: 22 });
    ta.input?.setAttribute("spellcheck", "false"); ta.input?.classList.add("mono");
    const msg = h("div", {}, kb("ui:text", { text: T.fileHint, variant: "muted" }));
    api("GET", "/api/settings").then((r) => { ta.input.value = r.text; ta.value = r.text; msg.replaceChildren(kb("ui:text", { text: `${r.path} — ${T.fileHint}`, variant: "muted" })); });
    pane.append(msg, ta.el, h("div", { class: "row end" }, btn(T.save, "primary", async () => {
      try { const r = await api("PUT", "/api/settings", { text: ta.input.value }); if (r.saved) { toast(T.saved); await reload(); } else msg.replaceChildren(callout("danger", T.notSaved, r.problems.join("\n"))); } catch (e) { msg.replaceChildren(callout("danger", e.message)); }
    })));
  } else if (tab === "ext") {
    const ext = S.desc.panels.filter((p) => !p.builtin);
    pane.append(group(T.extPanels, null, ext.length ? kb("ui:list", { items: ext.map((p) => ({ title: p.title, meta: p.name })) }) : emptyEl()),
      group(T.extViews, null, S.desc.views.length ? kb("ui:list", { items: S.desc.views.map((v) => ({ title: v })) }) : emptyEl()),
      group(T.surface, "<config>/ext/console.toml — cpt ext status / cpt ext accept", kb("ui:text", { text: S.desc.surface || T.noSurface })));
  }
  modal(T.settings, body, [{ label: T.close, result: true }], true);
}

// Saving one of cpt's settings: what cpt said, then (for operator's files) the accept.
async function saveSetting(method, path, body, after) {
  try {
    const r = await api(method, path, body);
    if (!r.saved) { toast(`${T.notSaved}: ${(r.problems || []).join(" / ")}`, "bad"); return false; }
    toast(r.accept ? T.needAccept : T.labelSaved);
    if (after) after();
    return true;
  } catch (e) { toast(e.message, "bad"); return false; }
}
function acceptBar(st, person, again) {
  const changed = [...(st?.added || []), ...(st?.changed || []), ...(st?.removed || [])];
  if (!st || st.accepted !== false) return null;
  const c = callout("warning", `${T.changedFiles}: ${changed.join(", ")}`, T.opHint);
  if (person) c.append(h("div", { class: "row" }, btn(T.accept, "primary", async () => {
    $("modal").close();
    await doAction({ kind: "person", label: T.accept, argv: ["ext", "accept"], fields: [], confirm: `${T.changedFiles}: ${changed.join(", ")}` });
    await reload(); again();
  })));
  return c;
}
const viewOnlyNote = () => callout("info", T.viewOnly, T.viewOnlyHint);
const loading = () => kb("ui:skeleton", { lines: 4, shape: "card" });
const EFFORTS = ["", "minimal", "low", "medium", "high", "xhigh", "max"];
const AGENTS = ["claude", "codex", "devin", "grok", "agy"];

function llmEditor() {
  const wrap = h("div", {}, loading());
  const again = () => { $("modal").open && $("modal").close(); openSettings("llms"); };
  api("GET", "/api/llms").then((r) => {
    const conns = (r.connections || []).filter((x) => x.kind === "llm");
    const ro = !r.person;
    const known = [...new Set([...(r.models?.set || []), ...(r.models?.builtin || [])].map((m) => m.model))];
    const withModels = (f) => { f.input?.setAttribute("list", "known-models"); return f; };
    const contract = (x) => {
      const model = withModels(field("ui:text-field", { label: T.defModel, value: x.model || "", disabled: ro }));
      const models = field("ui:textarea", { label: T.allowedModels, value: (x.models || []).join("\n"), rows: 3, disabled: ro });
      const effort = field("ui:select", { label: T.effort, value: x.effort || "", options: opts(EFFORTS, EFFORTS.map((e) => e || T.unset)), disabled: ro });
      return kb("ui:section", { title: x.name, description: `${T.agent}: ${x.agent}` }, model.el, models.el, effort.el,
        h("div", { class: "row end" },
          btn(T.remove, "ghost", () => confirm(`${T.remove}: ${x.name}?`) && saveSetting("PUT", "/api/llms", { name: x.name, remove: true }, again), { disabled: ro }),
          btn(T.save, "primary", () => saveSetting("PUT", "/api/llms", { name: x.name, model: model.get(), models: models.get(), effort: effort.get() }, again), { disabled: ro })));
    };
    const nName = field("ui:text-field", { label: T.contractName, placeholder: "b-sonnet", disabled: ro, required: true });
    const nAgent = field("ui:select", { label: T.agent, value: "claude", options: opts(AGENTS), disabled: ro });
    const nModel = withModels(field("ui:text-field", { label: T.defModel, disabled: ro }));
    const nModels = field("ui:textarea", { label: T.allowedModels, rows: 3, disabled: ro });
    const nEffort = field("ui:select", { label: T.effort, value: "", options: opts(EFFORTS, EFFORTS.map((e) => e || T.unset)), disabled: ro });
    const detected = kb("ui:table", { columns: [{ key: "name", label: "LLM" }, { key: "detail", label: "", mono: true }, { key: "x", label: "", align: "end" }],
      rows: (r.detected || []).map((d) => ({ name: d.found.name, detail: d.found.detail, x: "" })) });
    detected.querySelectorAll("tbody tr").forEach((tr, i) => {
      const d = (r.detected || [])[i]; const td = tr.lastElementChild; if (!d || !td) return;
      td.replaceChildren(d.defined_in_connections ? badgeEl(T.inConn, "success") : d.found.connection ? btn(T.addToConn, "secondary", () => saveSetting("PUT", "/api/llms", { add: d.found.connection }, again), { small: true, disabled: ro }) : d.found.usable_by_cpt_run ? "" : badgeEl(T.notUsable, "neutral"));
    });
    const windows = (r.models?.set || []).map((m) => ({ ...m, mine: true })).concat((r.models?.builtin || []).map((m) => ({ ...m, mine: false })));
    const winTable = kb("ui:table", { columns: [{ key: "model", label: T.modelId, mono: true }, { key: "context", label: T.context, align: "end" }, { key: "output", label: T.output, align: "end" }, { key: "x", label: "", align: "end" }],
      rows: windows.map((m) => ({ model: m.model, context: fmtTokens(m.context), output: fmtTokens(m.output), x: "" })) });
    winTable.querySelectorAll("tbody tr").forEach((tr, i) => {
      const m = windows[i]; const td = tr.lastElementChild; if (!m || !td) return;
      td.replaceChildren(m.mine ? btn(T.remove, "ghost", () => saveSetting("PUT", "/api/models", { model: m.model, remove: true }, again), { small: true, disabled: ro }) : badgeEl(T.builtinTable, "neutral"));
    });
    const wModel = withModels(field("ui:text-field", { label: T.modelId, disabled: ro }));
    const wCtx = field("ui:text-field", { label: T.context, placeholder: "1000000", disabled: ro });
    const wOut = field("ui:text-field", { label: T.output, placeholder: "128000", disabled: ro });
    const builtins = conns.filter((x) => x.builtin).map((x) => x.name);
    wrap.replaceChildren(
      h("datalist", { id: "known-models" }, known.map((m) => h("option", { value: m }))),
      acceptBar(r.status, r.person, again) || h("span", {}),
      ro ? viewOnlyNote() : h("span", {}),
      r.error ? callout("danger", r.error) : h("span", {}),
      group(T.contracts, [r.file, builtins.length ? `${T.builtinLlm}: ${builtins.join(", ")}` : ""].filter(Boolean).join("\n"),
        h("div", { class: "cards" }, conns.filter((x) => !x.builtin).map(contract)),
        kb("ui:disclosure", { summary: `＋ ${T.newContract}` }, nName.el, nAgent.el, nModel.el, nModels.el, nEffort.el,
          h("div", { class: "row end" }, btn(T.save, "primary", () => saveSetting("PUT", "/api/llms", { name: nName.get(), agent: nAgent.get(), model: nModel.get(), models: nModels.get(), effort: nEffort.get() }, again), { disabled: ro })))),
      group(T.detected, null, detected),
      group(T.windows, null, winTable,
        h("div", { class: "row fields" }, wModel.el, wCtx.el, wOut.el, btn(T.save, "primary", () => saveSetting("PUT", "/api/models", { model: wModel.get(), context: wCtx.get(), output: wOut.get() }, again), { disabled: ro }))));
  }).catch((e) => wrap.replaceChildren(callout("danger", e.message)));
  return wrap;
}

function compartmentEditor(want) {
  const wrap = h("div", {}, loading());
  api("GET", "/api/labels").then((r) => {
    const ro = !r.person;
    const names = (r.names || []).map((n) => n.name);
    const items = r.items || [];
    let cur = items.find((l) => l.compartment === want) || items.find((l) => l.compartment === S.compartment) || items[0];
    const again = () => { $("modal").open && $("modal").close(); openSettings("compartments2", cur && cur.compartment); };
    const draw = () => {
      const l = cur;
      if (!l) return wrap.replaceChildren(emptyEl());
      const info = l.label || {};
      const allow = new Set(info.allow || []);
      const pick = field("ui:select", { label: T.compartment, value: l.compartment, options: items.map((x) => ({ value: x.compartment, label: x.compartment })), help: l.file }, (v) => { cur = items.find((x) => x.compartment === v); draw(); });
      const allowBox = h("div", { class: "checks" }, [...new Set([...names, ...allow])].map((n) => field("ui:checkbox", { label: n, value: allow.has(n), disabled: ro }, (on) => { on ? allow.add(n) : allow.delete(n); }).el));
      const extraAllow = field("ui:text-field", { label: T.allowMore, placeholder: "host.example.com, claude-ai:Gmail", disabled: ro });
      const roles = (info.roles || []).map((x) => ({ ...x }));
      const roleList = h("div", { class: "cards" });
      const list = (v) => (v == null ? "" : v.join(", "));
      const parse = (t) => { const x = String(t || "").trim(); return x === "" ? null : x.split(/[,\n]/).map((y) => y.trim()).filter(Boolean); };
      const drawRoles = () => roleList.replaceChildren(...roles.map((x, i) => kb("ui:section", { title: x.name || T.roleName },
        field("ui:text-field", { label: T.roleName, value: x.name || "", disabled: ro, required: true }, (v) => { x.name = v; }).el,
        field("ui:text-field", { label: T.roleLlms, value: list(x.llms), disabled: ro }, (v) => { x.llms = parse(v); }).el,
        field("ui:text-field", { label: T.roleConns, value: list(x.connections), disabled: ro }, (v) => { x.connections = parse(v); }).el,
        field("ui:text-field", { label: T.roleWrite, value: list(x.write), disabled: ro }, (v) => { x.write = parse(v); }).el,
        field("ui:switch", { label: T.roleShell, value: x.shell !== false, disabled: ro }, (v) => { x.shell = !!v; }).el,
        field("ui:text-field", { label: T.roleInstr, value: x.instructions || "", disabled: ro }, (v) => { x.instructions = v; }).el,
        h("div", { class: "row end" }, btn(T.remove, "ghost", () => { roles.splice(i, 1); drawRoles(); }, { disabled: ro })))));
      drawRoles();
      const raw = field("ui:textarea", { label: T.rawLabel, hide_label: true, value: l.text, rows: 14, disabled: ro });
      raw.input?.setAttribute("spellcheck", "false"); raw.input?.classList.add("mono");
      const others = ["intake", "recipe", "channel"].flatMap((k) => (info[k] || []).map((n) => `${k}.${n}`)).concat(info.talk ? ["talk"] : [], info.keep ? ["keep"] : []);
      const save = (body) => saveSetting("PUT", `/api/labels/${encodeURIComponent(l.compartment)}`, { was: l.sha256, ...body }, () => { reload(); again(); });
      wrap.replaceChildren(
        ro ? viewOnlyNote() : h("span", {}),
        l.error ? callout("danger", l.error) : h("span", {}),
        pick.el,
        group(T.allow, T.allowHint, allowBox, extraAllow.el),
        group(T.roles, T.rolesHint, roleList, h("div", { class: "row" }, btn(`＋ ${T.addRole}`, "secondary", () => { roles.push({ name: "", shell: true }); drawRoles(); }, { disabled: ro }))),
        others.length ? kb("ui:text", { text: `${T.other}: ${others.join(", ")}`, variant: "muted" }) : h("span", {}),
        h("div", { class: "row end" }, btn(T.save, "primary", () => save({ allow: [...allow, ...(parse(extraAllow.get()) || [])], roles: roles.filter((x) => (x.name || "").trim()) }), { disabled: ro })),
        kb("ui:disclosure", { summary: T.rawLabel }, raw.el, h("div", { class: "row end" }, btn(T.save, "primary", () => save({ text: raw.input.value }), { disabled: ro }))));
    };
    draw();
  }).catch((e) => wrap.replaceChildren(callout("danger", e.message)));
  return wrap;
}

function operatorEditor(want) {
  const wrap = h("div", {}, loading());
  api("GET", "/api/operator").then((r) => {
    const files = r.files || [];
    const st = r.status || {};
    const ta = field("ui:textarea", { label: T.file, hide_label: true, rows: 18, disabled: !r.person });
    ta.input?.setAttribute("spellcheck", "false"); ta.input?.classList.add("mono");
    const msg = h("div", {});
    const path = h("div", {});
    // The file as it was read: written back only if it is still so ("" : no file yet).
    let current = null, sha = "";
    async function load(file) {
      if (file === "+") { const n = prompt(T.newFile); if (!n) return; file = n; }
      if (!file) return;
      try { const x = await api("GET", `/api/operator/file?file=${encodeURIComponent(file)}`); current = file; sha = x.exists ? (x.sha256 || "") : ""; ta.input.value = x.text; path.replaceChildren(kb("ui:text", { text: x.path, variant: "caption" })); msg.replaceChildren(); }
      catch (e) { msg.replaceChildren(callout("danger", e.message)); }
    }
    const sel = field("ui:select", { label: T.pick, value: want || "", placeholder: `— ${T.pick} —`,
      options: [...files.map((f) => ({ value: f.file, label: `${f.file}  [${f.state}]` })), { value: "+", label: `＋ ${T.newFile}` }] }, load);
    const again = () => openSettings("operator", current);
    wrap.replaceChildren(
      acceptBar(st, r.person, again) || callout("success", T.allAccepted),
      r.person ? h("span", {}) : viewOnlyNote(),
      sel.el, path, ta.el, msg,
      h("div", { class: "row end" }, kb("ui:text", { text: T.opHint, variant: "caption" }),
        btn(T.save, "primary", async () => {
          if (!current) return;
          try { const x = await api("PUT", "/api/operator/file", { file: current, text: ta.input.value, if_sha256: sha }); if (x.saved) { toast(T.saved); $("modal").close(); await reload(); again(); } else msg.replaceChildren(callout("danger", T.notSaved, x.problems.join("\n"))); }
          catch (e) { msg.replaceChildren(callout("danger", e.message)); }
        }, { disabled: !r.person })));
    if (want) load(want);
  }).catch((e) => wrap.replaceChildren(callout("danger", e.message)));
  return wrap;
}

function layoutEditor() {
  const c = S.desc.config;
  let name = S.layout;
  let draft = JSON.parse(JSON.stringify(c.layout[name]));
  const wrap = h("div", {});
  const draw = () => {
    const names = Object.keys(c.layout);
    const pick = field("ui:select", { label: T.layout, value: name, options: [...names.map((n) => ({ value: n, label: c.layout[n].title || n })), ...(!c.layout[name] ? [{ value: name, label: name }] : []), { value: "+", label: `＋ ${T.newLayout}` }] }, (v) => {
      if (v === "+") { const n = prompt(T.name + " (a-z 0-9 -)"); if (!n) return draw(); name = n; draft = { title: n, columns: 12, panel: [] }; } else { name = v; draft = JSON.parse(JSON.stringify(c.layout[name])); }
      draw();
    });
    const panelOpts = S.desc.panels.map((x) => ({ value: x.name, label: `${x.title} (${x.name})` }));
    const rows = draft.panel.map((p, i) => h("div", { class: "editor-row" },
      field("ui:select", { label: T.panel, hide_label: i > 0, value: p.use, options: panelOpts }, (v) => { p.use = v; drawPreview(); }).el,
      field("ui:text-field", { label: T.span, hide_label: i > 0, type: "number", min: 1, max: draft.columns, value: p.span ?? 6 }, (v) => { p.span = Number(v); drawPreview(); }).el,
      field("ui:text-field", { label: T.rows, hide_label: i > 0, type: "number", min: 1, max: 6, value: p.rows ?? 1 }, (v) => { p.rows = Number(v); drawPreview(); }).el,
      h("div", { class: "row" },
        btn("↑", "ghost", () => { [draft.panel[i - 1], draft.panel[i]] = [draft.panel[i], draft.panel[i - 1]]; draw(); }, { small: true, "aria-label": T.up, disabled: i === 0 }),
        btn("↓", "ghost", () => { [draft.panel[i + 1], draft.panel[i]] = [draft.panel[i], draft.panel[i + 1]]; draw(); }, { small: true, "aria-label": T.down, disabled: i === draft.panel.length - 1 }),
        btn("✕", "ghost", () => { draft.panel.splice(i, 1); draw(); }, { small: true, "aria-label": T.del }))));
    const preview = h("div", { class: "preview-grid" });
    const drawPreview = () => {
      preview.style.setProperty("grid-template-columns", `repeat(${draft.columns}, 1fr)`);
      preview.replaceChildren(...draft.panel.map((p) => h("div", { style: { "grid-column": `span ${Math.min(p.span || 6, draft.columns)}`, "grid-row": `span ${p.rows || 1}` }, text: p.use })));
    };
    drawPreview();
    wrap.replaceChildren(
      group(T.layout, null, pick.el,
        h("div", { class: "row fields" },
          field("ui:text-field", { label: T.title, value: draft.title || "" }, (v) => { draft.title = v; }).el,
          field("ui:text-field", { label: T.columns, type: "number", min: 1, max: 24, value: draft.columns }, (v) => { draft.columns = Number(v); draw(); }).el)),
      group(`${T.panel} · ${T.span} · ${T.rows}`, null, ...rows, h("div", { class: "row" }, btn(`＋ ${T.add}`, "secondary", () => { draft.panel.push({ use: "works", span: 6, rows: 1 }); draw(); }))),
      group(T.preview, null, preview),
      h("div", { class: "row end" },
        c.layout[name] && names.length > 1 ? btn(T.del, "danger", async () => {
          if (!confirm(T.deleteLayout)) return;
          try { const r = await api("DELETE", `/api/layouts/${encodeURIComponent(name)}`); if (!r.saved) return toast(`${T.notSaved}: ${r.problems.join("; ")}`, "bad"); toast(T.saved); $("modal").close(); await reload(); } catch (e) { toast(e.message, "bad"); }
        }) : null,
        btn(T.save, "primary", async () => {
          try { const r = await api("PUT", `/api/layouts/${encodeURIComponent(name)}`, { layout: draft }); if (!r.saved) return toast(`${T.notSaved}: ${r.problems.join("; ")}`, "bad"); toast(T.saved); S.layout = name; await reload(); } catch (e) { toast(e.message, "bad"); }
        })));
  };
  draw();
  return wrap;
}

// ---------------------------------------------------------------- start
async function start() {
  $("btn-refresh").onclick = refreshAll;
  $("btn-pause").onclick = togglePause;
  $("btn-palette").onclick = openPalette;
  $("btn-theme").onclick = cycleTheme;
  $("btn-settings").onclick = () => openSettings();
  $("drawer-close").onclick = closeDrawer;
  $("scrim").onclick = closeDrawer;
  document.addEventListener("visibilitychange", () => { if (!document.hidden && !S.paused && S.frames.length) { S.missed = false; refreshAll(); } });
  try { S.desc = await api("GET", "/api/console"); } catch (e) {
    $("grid").replaceChildren(h("div", { class: "panel" }, callout("danger", e.message)));
    return;
  }
  await loadMessages();
  S.paused = !!S.desc.config.refresh.paused;
  applyLook();
  for (const v of S.desc.views) document.head.append(h("script", { src: `/views/${encodeURIComponent(v)}.js` }));
  const p = new URLSearchParams(location.search);
  S.compartment = p.get("compartment");
  const want = p.get("layout");
  S.layout = want && S.desc.config.layout[want] ? want : S.desc.config.start;
  drawChrome(); loadLayout();
  live();
}
start();
