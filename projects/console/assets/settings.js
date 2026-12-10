// cpt console: the settings. A side bar (search, then "home", what you want to do, the
// items, the raw files), and one pane. Every choice comes from cpt's answers (cpt agents,
// cpt connections, cpt label show, the projects' forms): the page names no agent, model or
// effort itself. A saved change shows where it stands: draft → waiting for the person's
// accept → in effect, as cpt reads it again.
//
// The page's helpers come in `E` (from app.js): nothing here is global.

const W = {
  ja: {
    search: "設定を検索", home: "ホーム", want: "やりたいこと", items: "項目", advanced: "詳細",
    ai: "AI（LLM・モデル）", compartments: "コンパートメント", devices: "音声・機器", look: "見た目", layouts: "レイアウト", keys: "キー",
    operator: "運用者のファイル（直接）", file: "console.toml（直接）", ext: "拡張",
    kitsTitle: "キットでできること", noKits: "入っているキットはありません", noKitsHint: "キットは端末で cpt kit install <フォルダ> で入れます。入れると、ここに準備の手順が出ます。",
    left: (n) => `あと ${n} つ`, ready: "準備OK", openKits: "キットの画面を開く",
    pending: "承認を待っている変更", pendingHint: "次は責任を引き受ける操作です。内容を確かめてから承認してください。承認するまで、この変更に頼る自動の処理は止まっています。",
    nothingPending: "承認を待っている変更はありません", checks: "確かめること", allGood: "問題は見つかっていません",
    needsLogin: "この機械にあるが、まだ使えません", notInConn: "見つかったが契約がありません",
    draft: "下書き", waiting: "承認待ち", effective: "有効", nextLaunch: "次にセッションを起動したときから効きます",
    machine: "この機械で使えるもの", contracts: "契約（connections.toml）", contractsHint: "契約は、どのエージェントをどのモデル・エフォートで使うかの決まりです。コンパートメントの allow で名前を許すと使えます。",
    newContract: "新しい契約", name: "名前", agent: "エージェント", model: "既定のモデル", tier: "区分", allTiers: "すべて",
    fast: "速い", balanced: "標準", deep: "深い", other: "その他（入力）", otherId: "モデル ID", allowed: "使ってよいモデル", noLimit: "制限しない（どのモデルも）",
    otherIds: "そのほかの ID（カンマ区切り）", effort: "既定のエフォート", unset: "（なし）", noEffort: "このエージェントはエフォートを取りません（モデルの名前で決まります）",
    save: "保存", remove: "外す", makeContract: "契約を作る", addConn: "契約に足す", defined: "契約あり", builtinNote: "組み込み（設定するときは契約を作ります）",
    windows: "コンテクストの窓（models.toml）", windowsHint: "アダプターが示す値に足したり上書きしたりします。末尾の * で前方一致。区分（tier）とエージェントも書けます。",
    modelId: "モデル ID", context: "コンテクスト", output: "出力", yours: "あなたの設定", builtin: "アダプター", noModels: "このエージェントはモデルの一覧を示しません。ID を入力するか、models.toml に agent を書いて足します。",
    compartment: "コンパートメント", allow: "使ってよいもの（allow）", allowHint: "このコンパートメントの作業が使ってよい LLM・接続", allowMore: "そのほか（ホスト名など、カンマ区切り）",
    roles: "役割", rolesHint: "役割は allow の中から、使えるもの・書ける場所を狭めます。", addRole: "役割を足す", roleName: "役割の名前",
    narrowNot: "狭めない（allow のまま）", pick: "選ぶ", noneAtAll: "何も使わない", llms: "使う LLM", conns: "使う接続", write: "書けるフォルダ", writeAny: "制限しない", writeNone: "書かない",
    writeMore: "そのほかのフォルダ（カンマ区切り）", shell: "シェルを使う", instr: "最初に渡す指示のファイル", raw: "ラベルを直接編集",
    widens: "この変更は権限を広げます", widensHint: "広げる変更は人の判断です。規則やセッションからはできません。保存すると監査ログに残ります。", widenSave: "広げて保存する",
    narrows: "狭めるだけの変更です", saved: "保存しました", notSaved: "保存できません", labelSaved: "ラベルを書きました（監査ログに残ります）",
    voice: "声で入力する（押して話す）", voiceOn: "使えます：上の 🎙 を押している間だけ録音し、文字にして入力欄に入れます（自動では送りません）。",
    voiceOff: "まだ使えません：文字起こしのプログラムを ext/console.toml の [voice] に登録し、端末で cpt ext accept します。",
    voiceHow: "登録の例", forms: "拡張の設定", noForms: "フォームを出している拡張はありません", formsHint: "プロジェクトが console.form.json を出すと、ここで選んで設定できます（cpt-console project-panel install）。",
    addEntry: "追加", entryName: "名前（英数字・-・_）", viewOnly: "見るだけ", viewOnlyHint: "端末で cpt-console gui を起動すると、この画面から設定・承認ができます。",
    accept: "承認する", loading: "読み込み中…", noResults: "見つかりません",
    theme: "テーマ", style: "デザイン", density: "密度", comfortable: "ゆったり", compact: "詰める", accent: "アクセント色", scale: "文字の大きさ",
    behaviour: "動き", locale: "言語", seconds: "更新の間隔（秒）", start: "最初に開くレイアウト", surface: "質問に答える拡張", noSurface: "（なし：拡張の質問は端末で答えます）",
    styleHint: "Kyberion のデザインスタイル（KDS）", accentHint: "既定（#2f6fed）ならスタイルの色のまま",
    extPanels: "拡張のパネル", extViews: "表示スクリプト", fileHint: "コメントは残ります。保存の前に検査します。",
  },
  en: {
    search: "Search settings", home: "Home", want: "What you want to do", items: "Items", advanced: "Advanced",
    ai: "AI (LLMs, models)", compartments: "Compartments", devices: "Voice & devices", look: "Look", layouts: "Layouts", keys: "Keys",
    operator: "Operator's files (raw)", file: "console.toml (raw)", ext: "Extensions",
    kitsTitle: "What kits do", noKits: "No kit is installed", noKitsHint: "Install one at a terminal with cpt kit install <folder>; its steps show here.",
    left: (n) => `${n} to go`, ready: "Ready", openKits: "Open the kits",
    pending: "Changes waiting for your accept", pendingHint: "Next is an act of responsibility: look at the change, then accept it. Until then, what relies on it is stopped.",
    nothingPending: "No change waits for your accept", checks: "To look at", allGood: "Nothing found",
    needsLogin: "On this machine, not usable yet", notInConn: "Found, with no contract",
    draft: "Draft", waiting: "Waiting for accept", effective: "In effect", nextLaunch: "Applies from the next session launched",
    machine: "Usable on this machine", contracts: "Contracts (connections.toml)", contractsHint: "A contract says which agent runs with which model and effort. A compartment's allow names it to use it.",
    newContract: "New contract", name: "Name", agent: "Agent", model: "Default model", tier: "Tier", allTiers: "All",
    fast: "Fast", balanced: "Balanced", deep: "Deep", other: "Other (type it)", otherId: "Model id", allowed: "Models it may use", noLimit: "No limit (any model)",
    otherIds: "Other ids (comma separated)", effort: "Default effort", unset: "(none)", noEffort: "This agent takes no effort (its models name it)",
    save: "Save", remove: "Remove", makeContract: "Make a contract", addConn: "Add as a contract", defined: "has a contract", builtinNote: "Built in (make a contract to set it)",
    windows: "Context windows (models.toml)", windowsHint: "Adds to or overrides the adapters' values. A trailing * covers versions. A tier and an agent may be given too.",
    modelId: "Model id", context: "Context", output: "Output", yours: "Yours", builtin: "Adapter", noModels: "This agent lists no models: type an id, or list some in models.toml with agent.",
    compartment: "Compartment", allow: "What it may use (allow)", allowHint: "The LLMs and connections this compartment's work may use", allowMore: "Others (hosts, ..., comma separated)",
    roles: "Roles", rolesHint: "A role narrows what it may use and write, within allow.", addRole: "Add a role", roleName: "Role name",
    narrowNot: "Do not narrow (as allow)", pick: "Pick", noneAtAll: "None", llms: "LLMs", conns: "Connections", write: "Folders it writes", writeAny: "No limit", writeNone: "Writes nothing",
    writeMore: "Other folders (comma separated)", shell: "Uses a shell", instr: "Instructions file", raw: "Edit the label directly",
    widens: "This change widens what is allowed", widensHint: "Widening is the person's decision: no rule or session can do it. Saving it is recorded in the audit log.", widenSave: "Widen and save",
    narrows: "It only narrows", saved: "Saved", notSaved: "Not saved", labelSaved: "The label is written (recorded in the audit log)",
    voice: "Speak instead of typing (push to talk)", voiceOn: "Ready: hold 🎙 at the top to record; the text goes into the field you were in (never sent by itself).",
    voiceOff: "Not yet: register the transcription program in ext/console.toml [voice], then cpt ext accept at a terminal.",
    voiceHow: "How it is registered", forms: "Extensions' settings", noForms: "No extension gives a form", formsHint: "A project that gives console.form.json is set here (cpt-console project-panel install).",
    addEntry: "Add", entryName: "Name (letters, digits, - and _)", viewOnly: "View only", viewOnlyHint: "Start cpt-console gui at a terminal to set and accept from here.",
    accept: "Accept", loading: "Loading…", noResults: "Nothing found",
    theme: "Theme", style: "Design", density: "Density", comfortable: "Comfortable", compact: "Compact", accent: "Accent", scale: "Text size",
    behaviour: "Behaviour", locale: "Language", seconds: "Refresh every (s)", start: "Layout shown first", surface: "Extension that answers questions", noSurface: "(none: extensions' questions are answered at the terminal)",
    styleHint: "Kyberion's design style (KDS)", accentHint: "The default (#2f6fed) keeps the style's color",
    extPanels: "Extension panels", extViews: "View scripts", fileHint: "Comments are kept. Checked before it is saved.",
  },
};
let L = W.ja;

const STYLES = ["standard", "editorial", "midnight-signal", "graphite-executive", "aurora", "paper-minimal"];
// Sections, in the side bar's groups. Old tab names still open their section.
const SECTIONS = [["home", ""], ["ai", "items"], ["compartments", "items"], ["devices", "items"], ["look", "items"], ["layouts", "items"], ["keys", "items"], ["operator", "advanced"], ["file", "advanced"], ["ext", "advanced"]];
const ALIASES = { llms: "ai", compartments2: "compartments" };
// What the search finds, besides the sections' own names.
const FIND = {
  ja: { look: "テーマ デザイン 密度 アクセント 色 文字 言語 更新 間隔 最初", ai: "エージェント モデル エフォート 契約 コンテクスト 窓 claude codex", compartments: "allow 役割 ロール シェル 書ける フォルダ ラベル 接続",
    devices: "音声 声 マイク 文字起こし フォーム 拡張の設定", layouts: "レイアウト パネル 列", keys: "キー ショートカット", operator: "運用者 承認 accept toml", file: "console.toml 直接", ext: "拡張 パネル 表示 スクリプト surface" },
  en: { look: "theme design density accent color text language refresh start", ai: "agent model effort contract context window claude codex", compartments: "allow role shell write folder label connection",
    devices: "voice microphone transcription form extension settings", layouts: "layout panel columns", keys: "keys shortcuts", operator: "operator accept toml", file: "console.toml raw", ext: "extension panel view script surface" },
};

const TIER_ORDER = ["fast", "balanced", "deep"];

export function openSettingsPage(E, want = "home", arg) {
  L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  let section = ALIASES[want] || want || "home";
  const body = E.h("div", { class: "settings" });
  const pane = E.h("div", { class: "settings-pane" });
  const nav = E.h("nav", { class: "settings-nav", "aria-label": E.T.settings });
  const q = E.h("input", { type: "search", class: "kb-input settings-search", placeholder: L.search, "aria-label": L.search });
  const go = (s, a) => { section = s; drawNav(); draw(s, a); };
  const drawNav = () => {
    const term = q.value.trim().toLowerCase();
    const words = FIND[E.S.desc?.config.locale === "en" ? "en" : "ja"];
    const hit = (id) => !term || L[id].toLowerCase().includes(term) || (words[id] || "").toLowerCase().includes(term) || id.includes(term);
    const groups = [];
    let last = null;
    for (const [id, g] of SECTIONS) {
      if (!hit(id)) continue;
      if (g !== last && g) groups.push(E.h("div", { class: "settings-nav-group", text: L[g] }));
      last = g;
      groups.push(E.h("button", { type: "button", "aria-current": id === section ? "page" : undefined, onclick: () => go(id) }, L[id]));
      if (id === "home" && !term) groups.push(E.h("div", { class: "settings-nav-group", text: L.want }), ...kitLinks);
    }
    if (term) groups.push(...kitLinks.filter((b) => b.textContent.toLowerCase().includes(term)));
    nav.replaceChildren(q, ...(groups.length ? groups : [E.h("div", { class: "settings-nav-empty", text: L.noResults })]));
  };
  // The kits, as "what you want to do": filled in when cpt answers.
  let kitLinks = [];
  E.api("GET", `/api/kits${E.S.compartment ? `?compartment=${encodeURIComponent(E.S.compartment)}` : ""}`).then((r) => {
    kitLinks = (r.items || []).map((k) => E.h("button", { type: "button", class: "settings-nav-kit", "aria-current": section === `kit:${k.kit}` ? "page" : undefined, onclick: () => go(`kit:${k.kit}`) },
      String(k.kit), E.h("span", { class: "chip", "data-tone": k.ready ? "ok" : "warn", text: k.ready ? "✓" : String(k.left) })));
    drawNav();
  }).catch(() => {});
  q.addEventListener("input", drawNav);
  q.addEventListener("keydown", (e) => { if (e.key === "Enter") { const b = nav.querySelector("button"); if (b) b.click(); } });
  const draw = (s, a) => {
    pane.replaceChildren();
    const again = () => draw(s, a);
    if (s.startsWith("kit:")) return pane.append(E.kitPane({ kit: s.slice(4), compartment: E.S.compartment, inSettings: true }));
    const parts = { home, ai, compartments, devices, look, layouts: () => E.layoutEditor(), keys, operator: () => E.operatorEditor(a), file, ext };
    pane.append((parts[s] || home)(E, a, again, go));
  };
  body.append(nav, pane);
  drawNav(); draw(section, arg);
  E.modal(E.T.settings, body, [{ label: E.T.close, result: true }], true);
  setTimeout(() => q.focus(), 0);
}

// ---------------------------------------------------------------- shared bits
const row = (E, label, control, description, stacked) => E.kb("ui:setting-row", { label, description: description || undefined, layout: stacked ? "stacked" : undefined }, control);
const group = (E, title, description, ...rows) => E.kb("ui:settings-group", { title, description: description || undefined }, ...rows);
const loading = (E) => E.kb("ui:skeleton", { lines: 4, shape: "card" });
const viewOnly = (E) => E.callout("info", L.viewOnly, L.viewOnlyHint);
const list = (v) => (Array.isArray(v) ? v : String(v || "").split(/[,\n]/)).map((x) => String(x).trim()).filter(Boolean);
const fmtTokens = (n) => (n == null ? "—" : n >= 1e6 ? `${(n / 1e6).toFixed(n % 1e6 ? 1 : 0)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : String(n));
// Where a saved change stands: the three states, always beside what was changed.
export function stateChip(E, state) {
  const tone = { draft: "neutral", waiting: "warning", effective: "success" }[state] || "neutral";
  return E.h("span", { class: "state", "data-state": state, title: state === "effective" ? L.nextLaunch : undefined }, E.kb("ui:badge", { label: L[state] || state, tone }));
}
const pendingFiles = (st) => new Set([...(st?.added || []), ...(st?.changed || []), ...(st?.removed || [])]);
const fileState = (st, file) => (st && st.accepted === false && pendingFiles(st).has(file) ? "waiting" : "effective");

function acceptCallout(E, st, person, after) {
  const files = [...pendingFiles(st)];
  if (!st || st.accepted !== false) return null;
  const c = E.callout("warning", `${L.pending}: ${files.join(", ")}`, L.pendingHint);
  if (person) c.append(E.h("div", { class: "row" }, E.btn(L.accept, "primary", async () => {
    E.$("modal").close();
    await E.doAction({ kind: "person", label: L.accept, argv: ["ext", "accept"], fields: [], confirm: `${L.pending}: ${files.join(", ")}` });
    await E.reload(); if (after) after();
  })));
  return c;
}

// ---------------------------------------------------------------- home
function home(E, _a, again, go) {
  const wrap = E.h("div", {}, loading(E));
  const comp = E.S.compartment;
  Promise.all([
    E.api("GET", `/api/kits${comp ? `?compartment=${encodeURIComponent(comp)}` : ""}`).catch((e) => ({ error: e.message })),
    E.api("GET", "/api/operator").catch((e) => ({ error: e.message })),
    E.api("GET", "/api/llms").catch((e) => ({ error: e.message })),
  ]).then(([kits, op, llms]) => {
    const items = kits.items || [];
    // Windows' home: a few cards, each straight to its page.
    const cards = items.slice(0, 4).map((k) => E.h("button", { type: "button", class: "home-card", onclick: () => go(`kit:${k.kit}`) },
      E.h("strong", { text: String(k.kit) }),
      E.h("span", { class: "home-card-desc", text: String(k.description || "").split(/[.。:]/)[0] }),
      E.kb("ui:badge", { label: k.ready ? L.ready : L.left(k.left), tone: k.ready ? "success" : "warning" })));
    const kitGroup = group(E, L.kitsTitle, comp ? `${L.compartment}: ${comp}` : null,
      items.length ? E.h("div", { class: "home-cards" }, cards, items.length > 4 ? E.btn(L.openKits, "ghost", () => { E.$("modal").close(); E.openKits(); }) : null)
        : E.kb("ui:empty-state", { title: L.noKits, description: L.noKitsHint }));
    const pending = acceptCallout(E, op.status, op.person, again);
    const checks = [];
    for (const d of llms.detected || []) {
      if (d.defined_in_connections) continue;
      if (!d.found.usable_by_cpt_run) checks.push({ title: d.found.name, meta: L.needsLogin, tone: "warning" });
      else if (d.found.connection) checks.push({ title: d.found.name, meta: L.notInConn, tone: "info" });
    }
    for (const p of E.S.desc.problems || []) checks.push({ title: String(p), tone: "danger" });
    wrap.replaceChildren(
      kitGroup,
      group(E, L.pending, null, pending || E.kb("ui:text", { text: L.nothingPending, variant: "muted" })),
      group(E, L.checks, null, checks.length ? E.h("ul", { class: "checks-list" }, checks.map((c) => E.h("li", { "data-tone": c.tone }, E.h("strong", { text: c.title }), c.meta ? E.h("span", { text: c.meta }) : null,
        c.meta ? E.btn(L.ai, "ghost", () => go("ai"), { small: true }) : null))) : E.kb("ui:text", { text: L.allGood, variant: "muted" })));
  });
  return wrap;
}

// ---------------------------------------------------------------- AI: agents, contracts, models
// Choosing a model: the tier first, then the id; an id the adapter does not list is typed.
function modelPicker(E, agent, current, disabled) {
  const models = (agent?.models || []).slice().sort((a, b) => TIER_ORDER.indexOf(a.tier) - TIER_ORDER.indexOf(b.tier));
  const tiers = TIER_ORDER.filter((t) => models.some((m) => m.tier === t));
  const known = models.some((m) => m.model === current);
  let tier = (models.find((m) => m.model === current) || {}).tier || "";
  let value = current || "";
  let other = !!current && !known;
  const box = E.h("div", { class: "picker" });
  const draw = () => {
    const shown = models.filter((m) => !tier || m.tier === tier);
    const options = [{ value: "", label: L.unset }, ...shown.map((m) => ({ value: m.model, label: `${m.model}${m.context ? `  · ${fmtTokens(m.context)}` : ""}` })), { value: "\u0000other", label: L.other }];
    const sel = E.field("ui:select", { label: L.model, hide_label: true, value: other ? "\u0000other" : value, options, disabled }, (v) => {
      if (v === "\u0000other") { other = true; } else { other = false; value = v; }
      draw();
    });
    const typed = other ? E.field("ui:text-field", { label: L.otherId, value: known ? "" : value, disabled, placeholder: "model-id" }, (v) => { value = v; }) : null;
    const seg = tiers.length > 1 ? E.field("ui:segmented", { label: L.tier, hide_label: true, value: tier, options: [{ value: "", label: L.allTiers }, ...tiers.map((t) => ({ value: t, label: L[t] }))], disabled }, (v) => { tier = v; draw(); }) : null;
    box.replaceChildren(...[seg?.el, sel.el, typed?.el, models.length ? null : E.kb("ui:text", { text: L.noModels, variant: "caption" })].filter(Boolean));
  };
  draw();
  return { el: box, get: () => String(value || "").trim() };
}

// The models a contract may use: none chosen is "any", as cpt reads it.
function allowedPicker(E, agent, current, disabled) {
  const models = agent?.models || [];
  const chosen = new Set(current || []);
  const extra = (current || []).filter((m) => !models.some((x) => x.model === m));
  let any = !(current && current.length);
  const box = E.h("div", { class: "picker" });
  const draw = () => {
    const sw = E.field("ui:switch", { label: L.noLimit, value: any, disabled }, (v) => { any = !!v; draw(); });
    const checks = any ? null : E.h("div", { class: "checks" }, models.map((m) => E.field("ui:checkbox", { label: `${m.model}${m.tier ? ` (${L[m.tier]})` : ""}`, value: chosen.has(m.model), disabled }, (on) => { on ? chosen.add(m.model) : chosen.delete(m.model); }).el));
    const more = any ? null : E.field("ui:text-field", { label: L.otherIds, value: extra.join(", "), disabled }, (v) => { extra.splice(0, extra.length, ...list(v)); });
    box.replaceChildren(...[sw.el, checks, more?.el].filter(Boolean));
  };
  draw();
  return { el: box, get: () => (any ? [] : [...new Set([...[...chosen].filter((m) => models.some((x) => x.model === m)), ...extra])]) };
}

function effortPicker(E, agent, current, disabled) {
  const efforts = agent?.efforts || [];
  if (!efforts.length) return { el: E.kb("ui:text", { text: L.noEffort, variant: "caption" }), get: () => "" };
  const f = E.field(efforts.length + 1 <= 6 ? "ui:segmented" : "ui:select", { label: L.effort, hide_label: true, value: current || "", options: [{ value: "", label: L.unset }, ...efforts.map((e) => ({ value: e, label: e }))], disabled });
  return { el: f.el, get: () => f.get() };
}

function ai(E, _a, again) {
  const wrap = E.h("div", {}, loading(E));
  E.api("GET", "/api/llms").then((r) => {
    const ro = !r.person;
    const agents = r.agents?.items || [];
    const agentOf = (name) => agents.find((a) => a.name === name);
    const conns = (r.connections || []).filter((x) => x.kind === "llm");
    const st = r.status;
    const connState = () => fileState(st, "connections.toml");
    const save = (body, chipBox) => E.saveSetting("PUT", "/api/llms", body, async () => {
      chipBox?.replaceChildren(stateChip(E, "waiting"));
      setTimeout(again, 600);
    });
    // One contract: a row that opens (Fluent's SettingsExpander).
    const contract = (x) => {
      const a = agentOf(x.agent);
      const m = modelPicker(E, a, x.model, ro);
      const al = allowedPicker(E, a, x.models, ro);
      const ef = effortPicker(E, a, x.effort, ro);
      const chip = E.h("span", {}, stateChip(E, connState()));
      const tierOf = (a?.models || []).find((y) => y.model === x.model)?.tier;
      const summary = `${x.name} — ${a?.display || x.agent} · ${tierOf ? `${L[tierOf]} · ` : ""}${x.model || L.unset}${x.effort ? ` · ${x.effort}` : ""}`;
      return E.h("div", { class: "expander" }, E.kb("ui:disclosure", { summary },
        row(E, L.model, m.el, null, true), row(E, L.allowed, al.el, null, true), row(E, L.effort, ef.el),
        E.h("div", { class: "row end" }, chip,
          E.btn(L.remove, "ghost", () => confirm(`${L.remove}: ${x.name}?`) && save({ name: x.name, remove: true }, chip), { disabled: ro }),
          E.btn(L.save, "primary", () => save({ name: x.name, model: m.get(), models: al.get(), effort: ef.get() }, chip), { disabled: ro }))));
    };
    // A new contract: the agent first; its models and efforts follow it.
    const fresh = E.h("div", {});
    const drawFresh = (agentName) => {
      const a = agentOf(agentName) || agents[0];
      const name = E.field("ui:text-field", { label: L.name, placeholder: `${a?.name || "llm"}-default`, required: true, disabled: ro });
      const pick = E.field("ui:select", { label: L.agent, value: a?.name, options: agents.map((x) => ({ value: x.name, label: x.display })), disabled: ro }, (v) => drawFresh(v));
      const m = modelPicker(E, a, "", ro);
      const ef = effortPicker(E, a, "", ro);
      const chip = E.h("span", {});
      fresh.replaceChildren(E.kb("ui:disclosure", { summary: `＋ ${L.newContract}` }, pick.el, name.el, row(E, L.model, m.el, null, true), row(E, L.effort, ef.el),
        E.h("div", { class: "row end" }, chip, E.btn(L.save, "primary", () => save({ name: name.get(), agent: a?.name, model: m.get(), effort: ef.get() }, chip), { disabled: ro }))));
      fresh.querySelector("details")?.setAttribute("open", "");
    };
    drawFresh(agents[0]?.name);
    fresh.querySelector("details")?.removeAttribute("open");
    // What this machine has (cpt llms).
    const machine = E.h("ul", { class: "checks-list" }, (r.detected || []).map((d) => E.h("li", { "data-tone": d.defined_in_connections ? "ok" : d.found.usable_by_cpt_run ? "info" : "warning" },
      E.h("strong", { text: d.found.name }), E.h("span", { class: "mono", text: d.found.detail || "" }),
      d.defined_in_connections ? E.badgeEl(L.defined, "success")
        : d.found.connection ? E.btn(L.addConn, "secondary", () => save({ add: d.found.connection }), { small: true, disabled: ro })
          : d.found.usable_by_cpt_run ? E.btn(L.makeContract, "secondary", () => { drawFresh(d.found.allow_name); fresh.scrollIntoView({ block: "nearest" }); }, { small: true, disabled: ro })
            : E.badgeEl(L.needsLogin, "warning"))));
    // The windows, for whoever needs them.
    const windows = (r.models?.set || []).map((m) => ({ ...m, mine: true })).concat((r.models?.builtin || []).map((m) => ({ ...m, mine: false })));
    const wTable = E.kb("ui:table", { columns: [{ key: "model", label: L.modelId, mono: true }, { key: "tier", label: L.tier }, { key: "context", label: L.context, align: "end" }, { key: "output", label: L.output, align: "end" }, { key: "x", label: "", align: "end" }],
      rows: windows.map((m) => ({ model: m.model, tier: m.tier ? L[m.tier] : "", context: fmtTokens(m.context), output: fmtTokens(m.output), x: "" })) });
    wTable.querySelectorAll("tbody tr").forEach((tr, i) => {
      const m = windows[i]; const td = tr.lastElementChild; if (!m || !td) return;
      td.replaceChildren(m.mine ? E.btn(L.remove, "ghost", () => E.saveSetting("PUT", "/api/models", { model: m.model, remove: true }, again), { small: true, disabled: ro }) : E.badgeEl(L.builtin, "neutral"));
    });
    const wModel = E.field("ui:text-field", { label: L.modelId, disabled: ro });
    const wCtx = E.field("ui:text-field", { label: L.context, placeholder: "1000000", disabled: ro });
    const wOut = E.field("ui:text-field", { label: L.output, placeholder: "128000", disabled: ro });
    const builtins = conns.filter((x) => x.builtin).map((x) => x.name);
    wrap.replaceChildren(
      ...[acceptCallout(E, st, r.person, again), ro ? viewOnly(E) : null, r.error ? E.callout("danger", r.error) : null].filter(Boolean),
      group(E, L.machine, null, machine),
      group(E, L.contracts, [L.contractsHint, builtins.length ? `${L.builtinNote}: ${builtins.join(", ")}` : ""].filter(Boolean).join("\n"),
        E.h("div", { class: "cards" }, conns.filter((x) => !x.builtin).map(contract)), fresh),
      E.kb("ui:disclosure", { summary: L.windows }, E.kb("ui:text", { text: L.windowsHint, variant: "caption" }), wTable,
        E.h("div", { class: "row fields" }, wModel.el, wCtx.el, wOut.el, E.btn(L.save, "primary", () => E.saveSetting("PUT", "/api/models", { model: wModel.get(), context: wCtx.get(), output: wOut.get() }, again), { disabled: ro }))));
  }).catch((e) => wrap.replaceChildren(E.callout("danger", e.message)));
  return wrap;
}

// ---------------------------------------------------------------- compartments: allow and roles
// "Do not narrow" (absent), "pick" (some), "none" (empty): three choices, never a blank field
// that means one of them.
function scopePicker(E, label, options, current, disabled, words = [L.narrowNot, L.pick, L.noneAtAll]) {
  let mode = current == null ? "any" : current.length ? "some" : "none";
  const chosen = new Set(current || []);
  const extra = (current || []).filter((x) => !options.includes(x));
  const box = E.h("div", { class: "picker" });
  const draw = () => {
    const seg = E.field("ui:segmented", { label, hide_label: true, value: mode, options: [{ value: "any", label: words[0] }, { value: "some", label: words[1] }, { value: "none", label: words[2] }], disabled }, (v) => { mode = v; draw(); });
    const checks = mode === "some" ? E.h("div", { class: "checks" }, options.map((n) => E.field("ui:checkbox", { label: n, value: chosen.has(n), disabled }, (on) => { on ? chosen.add(n) : chosen.delete(n); }).el)) : null;
    box.replaceChildren(...[seg.el, checks].filter(Boolean));
    box.dataset.extra = extra.join(",");
  };
  draw();
  return { el: box, get: () => (mode === "any" ? null : mode === "none" ? [] : [...chosen, ...extra]) };
}

function compartments(E, want, again) {
  const wrap = E.h("div", {}, loading(E));
  E.api("GET", "/api/labels").then((r) => {
    const ro = !r.person;
    const items = r.items || [];
    const kinds = Object.fromEntries((r.names || []).map((n) => [n.name, n.kind]));
    let cur = items.find((l) => l.compartment === want) || items.find((l) => l.compartment === E.S.compartment) || items[0];
    const draw = () => {
      const l = cur;
      if (!l) return wrap.replaceChildren(E.emptyEl());
      const info = l.label || {};
      const allow = new Set(info.allow || []);
      const pick = E.field("ui:select", { label: L.compartment, value: l.compartment, options: items.map((x) => ({ value: x.compartment, label: x.compartment })), help: l.file }, (v) => { cur = items.find((x) => x.compartment === v); draw(); });
      const allowBox = E.h("div", { class: "checks" }, [...new Set([...(r.names || []).map((n) => n.name), ...allow])].map((n) => E.field("ui:checkbox", { label: `${n}${kinds[n] ? ` · ${kinds[n]}` : ""}`, value: allow.has(n), disabled: ro }, (on) => { on ? allow.add(n) : allow.delete(n); drawRoles(); }).el));
      const extraAllow = E.field("ui:text-field", { label: L.allowMore, placeholder: "host.example.com, claude-ai:Gmail", disabled: ro });
      const roles = (info.roles || []).map((x) => ({ ...x }));
      const roleList = E.h("div", { class: "cards" });
      // A role narrows within allow: its choices are what allow names, by kind.
      const llmNames = () => [...allow].filter((n) => kinds[n] === "llm");
      const connNames = () => [...allow].filter((n) => kinds[n] !== "llm");
      const folders = () => [...new Set(["work", "out", "share", ...roles.flatMap((x) => x.write || [])])];
      const pickers = [];
      const drawRoles = () => {
        pickers.length = 0;
        roleList.replaceChildren(...roles.map((x, i) => {
          const p = {
            llms: scopePicker(E, L.llms, llmNames(), x.llms, ro),
            connections: scopePicker(E, L.conns, connNames(), x.connections, ro),
            write: scopePicker(E, L.write, folders(), x.write, ro, [L.writeAny, L.pick, L.writeNone]),
          };
          pickers[i] = p;
          return E.h("div", { class: "expander" }, E.kb("ui:disclosure", { summary: `${x.name || L.roleName}${x.shell === false ? "" : " · shell"}` },
            E.field("ui:text-field", { label: L.roleName, value: x.name || "", disabled: ro, required: true }, (v) => { x.name = v; }).el,
            row(E, L.llms, p.llms.el, null, true), row(E, L.conns, p.connections.el, null, true), row(E, L.write, p.write.el, null, true),
            row(E, L.shell, E.field("ui:switch", { label: L.shell, hide_label: true, value: x.shell !== false, disabled: ro }, (v) => { x.shell = !!v; }).el),
            E.field("ui:text-field", { label: L.instr, value: x.instructions || "", disabled: ro }, (v) => { x.instructions = v; }).el,
            E.h("div", { class: "row end" }, E.btn(L.remove, "ghost", () => { roles.splice(i, 1); drawRoles(); }, { disabled: ro }))));
        }));
      };
      drawRoles();
      const raw = E.field("ui:textarea", { label: L.raw, hide_label: true, value: l.text, rows: 14, disabled: ro });
      raw.input?.setAttribute("spellcheck", "false"); raw.input?.classList.add("mono");
      // Ask cpt what it would widen before saving; widening is said in words, and asked again.
      const save = async (body) => {
        try {
          const c = await E.api("POST", `/api/labels/${encodeURIComponent(l.compartment)}/check`, body);
          if (c.ok !== true) return E.toast(`${L.notSaved}: ${c.error}`, "bad");
          if (c.widens) {
            const yes = await E.modal(L.widens, [E.callout("danger", c.widens, L.widensHint)], [{ label: E.T.cancel, result: false, variant: "ghost" }, { label: L.widenSave, result: true, variant: "danger" }]);
            if (!yes) return;
          }
          const r2 = await E.api("PUT", `/api/labels/${encodeURIComponent(l.compartment)}`, { was: l.sha256, ...body });
          if (!r2.saved) return E.toast(`${L.notSaved}: ${(r2.problems || []).join(" / ")}`, "bad");
          E.toast(c.widens ? L.labelSaved : `${L.labelSaved} — ${L.narrows}`);
          await E.reload(); again();
        } catch (e) { E.toast(e.message, "bad"); }
      };
      const collect = () => roles.map((x, i) => ({ ...x, llms: pickers[i]?.llms.get(), connections: pickers[i]?.connections.get(), write: pickers[i]?.write.get() })).filter((x) => (x.name || "").trim());
      wrap.replaceChildren(
        ...[ro ? viewOnly(E) : null, l.error ? E.callout("danger", l.error) : null].filter(Boolean),
        pick.el,
        group(E, L.allow, L.allowHint, allowBox, extraAllow.el),
        group(E, L.roles, L.rolesHint, roleList, E.h("div", { class: "row" }, E.btn(`＋ ${L.addRole}`, "secondary", () => { roles.push({ name: "", shell: false }); drawRoles(); }, { disabled: ro }))),
        E.h("div", { class: "row end" }, E.btn(L.save, "primary", () => save({ allow: [...allow, ...list(extraAllow.get())], roles: collect() }), { disabled: ro })),
        E.kb("ui:disclosure", { summary: L.raw }, raw.el, E.h("div", { class: "row end" }, E.btn(L.save, "primary", () => save({ text: raw.input.value }), { disabled: ro }))));
    };
    draw();
  }).catch((e) => wrap.replaceChildren(E.callout("danger", e.message)));
  return wrap;
}

// ---------------------------------------------------------------- voice and the projects' forms
function devices(E, _a, again) {
  const wrap = E.h("div", {}, loading(E));
  Promise.all([E.api("GET", "/api/forms"), E.api("GET", "/api/llms").catch(() => ({}))]).then(([r, llms]) => {
    const ro = !r.person;
    const choices = {
      agents: (llms.agents?.items || []).map((a) => a.name),
      llms: (llms.connections || []).filter((c) => c.kind === "llm").map((c) => c.name),
      connections: (llms.connections || []).map((c) => c.name),
      compartments: E.S.desc.compartments || [],
      efforts: [...new Set((llms.agents?.items || []).flatMap((a) => a.efforts || []))],
      models: [...new Set((llms.agents?.items || []).flatMap((a) => (a.models || []).map((m) => m.model)))],
    };
    const voice = group(E, L.voice, null, E.callout(E.S.desc.voice ? "success" : "info", E.S.desc.voice ? L.voiceOn : L.voiceOff),
      E.S.desc.voice ? null : E.kb("ui:code", { title: L.voiceHow, language: "toml", code: "# <config>/ext/console.toml\n[voice]\ncommand = [\"/abs/cpt-voice\", \"--settings\", \"/abs/cpt\", \"transcribe-utterance\", \"local\"]\nsha256 = \"…\"   # shasum -a 256 /abs/cpt-voice\n" }));
    const forms = (r.items || []).map((f) => formCard(E, f, choices, ro, again));
    wrap.replaceChildren(voice,
      ...(r.problems || []).map((p) => E.callout("danger", p)),
      group(E, L.forms, L.formsHint, forms.length ? E.h("div", { class: "cards" }, forms) : E.kb("ui:text", { text: L.noForms, variant: "muted" })));
  }).catch((e) => wrap.replaceChildren(E.callout("danger", e.message)));
  return wrap;
}

const said = (E, v) => (v && typeof v === "object" ? v[E.S.desc?.config.locale === "en" ? "en" : "ja"] || v.ja || v.en || "" : v || "");

// A form drawn from its schema: values in, values out. cpt (and the project) decide what holds.
function formCard(E, f, choices, ro, again) {
  const values = JSON.parse(JSON.stringify(f.values || {}));
  const chip = E.h("span", {}, stateChip(E, "effective"));
  const fields = (schema, obj, path) => {
    const out = [];
    for (const [k, s] of Object.entries(schema.properties || {})) {
      const label = said(E, s.title) || k;
      const help = said(E, s.description) || undefined;
      const v = obj[k];
      if (s.type === "object" && s.additionalProperties) {
        obj[k] = obj[k] || {};
        const box = E.h("div", { class: "cards" });
        const drawMap = () => box.replaceChildren(...Object.keys(obj[k]).filter((n) => obj[k][n] !== null).map((n) => E.h("div", { class: "expander" }, E.kb("ui:disclosure", { summary: `${label}: ${n}` },
          ...fields(s.additionalProperties, (obj[k][n] = obj[k][n] || {}), `${path}${k}.${n}.`),
          E.h("div", { class: "row end" }, E.btn(L.remove, "ghost", () => { obj[k][n] = null; drawMap(); }, { disabled: ro }))))),
        E.h("div", { class: "row" }, E.btn(`＋ ${L.addEntry}`, "secondary", () => { const n = prompt(L.entryName); if (n && /^[A-Za-z0-9_-]+$/.test(n)) { obj[k][n] = {}; drawMap(); } }, { disabled: ro })));
        drawMap();
        out.push(group(E, label, help, box));
      } else if (s.type === "object") {
        obj[k] = obj[k] || {};
        out.push(group(E, label, help, ...fields(s, obj[k], `${path}${k}.`)));
      } else {
        out.push(row(E, label, input(E, s, v, ro, (x) => { obj[k] = x; }, choices), help, s.type === "array"));
      }
    }
    return out;
  };
  const body = fields(f.form.schema, values, "");
  const save = async () => {
    try {
      const r = await E.api("PUT", `/api/forms/${encodeURIComponent(f.name)}`, { values, if_sha256: f.sha256 || "" });
      if (!r.saved) return E.toast(`${L.notSaved}: ${(r.problems || []).join(" / ")}`, "bad");
      chip.replaceChildren(stateChip(E, "waiting"));
      E.toast(L.saved);
      setTimeout(again, 600);
    } catch (e) { E.toast(e.message, "bad"); }
  };
  return E.h("div", { class: "expander" }, E.kb("ui:disclosure", { summary: `${said(E, f.form.title)} — ${f.form.file}` },
    f.error ? E.callout("warning", String(f.error)) : null,
    f.form.description ? E.kb("ui:text", { text: said(E, f.form.description), variant: "caption" }) : null,
    ...body,
    E.h("div", { class: "row end" }, chip, E.btn(L.save, "primary", save, { disabled: ro }))));
}

function input(E, s, v, ro, set, choices) {
  const from = s["x-choices-from"] ? choices[s["x-choices-from"]] || [] : null;
  const opts = s.enum || from;
  if (s.type === "boolean") return E.field("ui:switch", { label: "", hide_label: true, value: v ?? s.default ?? false, disabled: ro }, (x) => set(!!x)).el;
  if (s.type === "array") {
    if (opts) {
      const chosen = new Set(v || []);
      return E.h("div", { class: "checks" }, opts.map((o) => E.field("ui:checkbox", { label: String(o), value: chosen.has(o), disabled: ro }, (on) => { on ? chosen.add(o) : chosen.delete(o); set([...chosen]); }).el));
    }
    return E.field("ui:textarea", { label: "", hide_label: true, value: (v || []).join("\n"), rows: 3, disabled: ro }, (x) => set(list(x))).el;
  }
  if (opts && opts.length) {
    const vals = opts.map(String);
    const known = v == null || vals.includes(String(v));
    const f = E.field(vals.length <= 4 && !from ? "ui:segmented" : "ui:select", { label: "", hide_label: true, value: v == null ? "" : String(v),
      options: [...(s.default == null ? [{ value: "", label: L.unset }] : []), ...vals.map((o) => ({ value: o, label: o })), ...(known ? [] : [{ value: String(v), label: String(v) }])], disabled: ro },
      (x) => set(x === "" ? null : s.type === "integer" || s.type === "number" ? Number(x) : x));
    return f.el;
  }
  const num = s.type === "integer" || s.type === "number";
  return E.field("ui:text-field", { label: "", hide_label: true, type: num ? "number" : "text", min: s.minimum, max: s.maximum, value: v ?? "", placeholder: s.default != null ? String(s.default) : s["x-path"] ? "/absolute/path" : undefined, disabled: ro },
    (x) => set(x === "" ? null : num ? Number(x) : x)).el;
}

// ---------------------------------------------------------------- look, keys, raw files
function look(E, _a, again) {
  const c = E.S.desc.config;
  const set = (key, then) => (v) => E.setValue(key, v).then((ok) => { if (ok && then) then(); });
  const seg = (name, values, current, labels, after) => E.field(values.length <= 5 ? "ui:segmented" : "ui:select", { label: name, hide_label: true, value: current, options: E.opts(values, labels) }, set(after.key, after.then)).el;
  const themes = ["auto", "light", "dark", ...Object.keys(c.theme)];
  const accent = E.h("input", { type: "color", class: "color", value: c.look.accent, "aria-label": L.accent, onchange: (e) => E.setValue("look.accent", e.target.value) });
  const scale = E.field("ui:slider", { label: L.scale, hide_label: true, min: 0.75, max: 1.5, step: 0.05, value: c.look.font_scale }, (v) => E.setValue("look.font_scale", Number(v)));
  const secs = E.field("ui:text-field", { label: L.seconds, hide_label: true, type: "number", min: 2, max: 3600, value: c.refresh.seconds });
  secs.input?.addEventListener("change", () => E.setValue("refresh.seconds", Number(secs.get())));
  return E.h("div", {},
    group(E, L.look, null,
      row(E, L.theme, seg(L.theme, themes, c.look.theme, null, { key: "look.theme", then: () => { E.S.themeOverride = null; again(); } })),
      row(E, L.style, seg(L.style, STYLES, c.look.style || "standard", null, { key: "look.style", then: again }), L.styleHint),
      row(E, L.density, seg(L.density, ["comfortable", "compact"], c.look.density, [L.comfortable, L.compact], { key: "look.density", then: again })),
      row(E, L.accent, accent, L.accentHint),
      row(E, `${L.scale} (${c.look.font_scale})`, scale.el)),
    group(E, L.behaviour, null,
      row(E, L.locale, seg(L.locale, ["ja", "en"], c.locale, ["日本語", "English"], { key: "locale", then: again })),
      row(E, L.seconds, secs.el),
      row(E, L.start, E.field("ui:select", { label: L.start, hide_label: true, value: c.start, options: Object.keys(c.layout).map((n) => ({ value: n, label: c.layout[n].title || n })) }, set("start")).el),
      row(E, L.surface, E.kb("ui:text", { text: E.S.desc.surface || L.noSurface, variant: "muted" }))));
}

function keys(E) {
  return group(E, L.keys, `[keys] — ${E.S.desc.commands.join(", ")}`, E.keysTable(E.S.desc.config.keys));
}

function file(E) {
  const ta = E.field("ui:textarea", { label: L.file, hide_label: true, rows: 22 });
  ta.input?.setAttribute("spellcheck", "false"); ta.input?.classList.add("mono");
  const msg = E.h("div", {}, E.kb("ui:text", { text: L.fileHint, variant: "muted" }));
  E.api("GET", "/api/settings").then((r) => { ta.input.value = r.text; ta.value = r.text; msg.replaceChildren(E.kb("ui:text", { text: `${r.path} — ${L.fileHint}`, variant: "muted" })); });
  return E.h("div", {}, msg, ta.el, E.h("div", { class: "row end" }, E.btn(L.save, "primary", async () => {
    try { const r = await E.api("PUT", "/api/settings", { text: ta.input.value }); if (r.saved) { E.toast(L.saved); await E.reload(); } else msg.replaceChildren(E.callout("danger", L.notSaved, r.problems.join("\n"))); } catch (e) { msg.replaceChildren(E.callout("danger", e.message)); }
  })));
}

function ext(E) {
  const x = E.S.desc.panels.filter((p) => !p.builtin);
  return E.h("div", {},
    group(E, L.extPanels, null, x.length ? E.kb("ui:list", { items: x.map((p) => ({ title: p.title, meta: p.name })) }) : E.emptyEl()),
    group(E, L.extViews, null, E.S.desc.views.length ? E.kb("ui:list", { items: E.S.desc.views.map((v) => ({ title: v })) }) : E.emptyEl()),
    group(E, L.surface, "<config>/ext/console.toml — cpt ext status / cpt ext accept", E.kb("ui:text", { text: E.S.desc.surface || L.noSurface })));
}
