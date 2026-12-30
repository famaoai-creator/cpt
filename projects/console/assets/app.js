// cpt console: draws cpt.panel/1 panels in the layouts of console.toml, with Kyberion's
// UI kit (the A2UI `kyberion-base` catalog, served at /ui/; see assets/kyberion-ui/SOURCE.json).
// Extension points (for view scripts declared in ext/console.toml):
//   CptConsole.registerView(type, (el, view, ctx) => {...})   a view type
//   CptConsole.registerCell(kind, (value, row) => Node|string) a cell kind
//   CptConsole.h(tag, attrs, ...children)                     DOM helper (text is never parsed as HTML)
//   CptConsole.kb(type, props, ...children)                   one kit component (ui:table, ui:metric, ...)
//   CptConsole.renderA2UI(el, components, {onAction})         a flat A2UI component list
// A panel may also give a view {type: "a2ui", components: [...]} without any script.
import { amount, drawExplore } from "/explore.js";
import { gradeCard } from "/grade.js";
import { renderComponent, renderA2UI, KB_STATUS_MESSAGE_KEYS } from "/ui/kyberion-ui.js";

// ---------------------------------------------------------------- key & API
const m = /[#&]k=([0-9a-f]+)/.exec(location.hash);
if (m) { sessionStorage.setItem("cpt-console-key", m[1]); history.replaceState(null, "", location.pathname + location.search); }
const KEY = sessionStorage.getItem("cpt-console-key") || "";

async function api(method, path, body, signal) {
  const r = await fetch(path, { method, headers: { "X-Cpt-Console": KEY, "Content-Type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body), cache: "no-store", signal });
  let j; try { j = await r.json(); } catch { j = { error: `HTTP ${r.status}` }; }
  if (!r.ok) {
    const x = new Error(j.error || `HTTP ${r.status}`);
    if (S.desc && isKeyError(x)) showKeyHelp(true);
    throw x;
  }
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

// ---------------------------------------------------------------- the key
// Opened without the key (or with an old one), the page must not sit dead: say what the
// key is, where the address comes from, and take a pasted address or key as the way back
// (Apple HIG: an empty or blocked state explains itself and offers the next step).
function showKeyHelp(wrong) {
  const tt = WORDS[(navigator.language || "ja").startsWith("en") ? "en" : "ja"];
  const input = h("input", { type: "text", class: "kb-input key-input", placeholder: "http://127.0.0.1:4570/#k=…", "aria-label": tt.keyPaste, autocomplete: "off", spellcheck: "false" });
  const msg = h("div", { class: "key-msg", role: "alert" });
  const open = () => {
    const v = input.value.trim();
    const m = /(?:#k=)?([0-9a-f]{24,128})/i.exec(v);
    if (!m) { msg.replaceChildren(callout("danger", tt.keyBad)); input.focus(); return; }
    sessionStorage.setItem("cpt-console-key", m[1].toLowerCase());
    location.reload();
  };
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") open(); });
  const page = h("div", { class: "key-help" },
    h("div", { class: "key-card" },
      h("div", { class: "brand key-brand" }, h("span", { class: "logo", "aria-hidden": true, text: "◧" }), h("span", { text: "cpt" })),
      h("h1", { text: wrong ? tt.keyWrong : tt.keyNeeded }),
      h("p", { class: "key-why", text: tt.keyWhy }),
      h("ol", { class: "key-steps" }, h("li", {}, tt.keyHow1pre, h("code", { text: "cpt-console gui" }), tt.keyHow1post), h("li", { text: tt.keyHow2 })),
      wrong ? h("p", { class: "key-why", text: tt.keyWrongHint }) : null,
      h("p", { class: "key-paste-label", text: tt.keyPaste }),
      h("div", { class: "row key-row" }, input, h("button", { type: "button", class: "kb-btn kb-btn--primary", onclick: open }, tt.keyOpen)),
      msg));
  document.body.replaceChildren(page);
  input.focus();
}
// The server's words for a missing or wrong key (server.rs `allowed`); matched loosely so
// a reworded error still lands on the guidance rather than a dead panel.
const isKeyError = (e) => /console's key|key is missing or wrong/i.test(String(e?.message || e));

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
// A day (`date`) or a time (`time`) field: a press anywhere on it opens the browser's own
// calendar or clock; typing goes on working.
function pickField(type, props) {
  const x = field("ui:text-field", props);
  if (x.input) {
    x.input.type = type;
    // Some browsers tell only `change`, and an emptied date tells nothing else.
    x.get = () => x.input.value;
    x.input.addEventListener("click", () => { try { x.input.showPicker(); } catch { /* read-only, or no picker: it is typed */ } });
  }
  return x;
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
const BADGE_JA = {
  running: "実行中", accepted: "受入済", decided: "決定済", confirmed: "確認済", done: "完了", active: "有効",
  delivered: "レビュー待ち", decide: "要判断", reopened: "再開", stated: "表明済", proposed: "提案", held: "保留", waiting: "待機中",
  aborted: "中断", rejected: "却下", stopped: "停止", failed: "失敗", withdrawn: "取下",
  policy: "規則の追加", dispatch: "振り分け", send: "送信", act: "書き込み", shadow: "影", live: "任せている", knowledge: "知識",
  answer: "質問", inform: "通知", review: "レビュー", release: "公開", accept: "受入", open: "進行中",
  due: "実行待ち", rework: "差し戻し",
};
const badgeEl = (label, tone, rawFlag = false) => {
  const raw = String(label);
  const shown = !rawFlag && S.desc?.config.locale !== "en" && BADGE_JA[raw] ? BADGE_JA[raw] : raw;
  const el = kb("ui:badge", { label: shown, tone: tone || WORD_TONE[raw] || "neutral" });
  if (shown !== raw) el.title = raw;
  return el;
};
const isKitStatus = (v) => typeof v === "string" && Object.prototype.hasOwnProperty.call(KB_STATUS_MESSAGE_KEYS, v);

  // ---------------------------------------------------------------- words
  const WORDS = {
    ja: { all: "すべて", compartments: "コンパートメント", refresh: "読み直す", pause: "自動更新を止める", resume: "自動更新を再開", paused: "停止中", updated: "更新", live: "ライブ", liveHint: "変わるとすぐ読み直します（cpt の記録を見ています）",
      settings: "設定", theme: "テーマ", palette: "コマンド", help: "キー操作", close: "閉じる", cancel: "やめる", ok: "実行", save: "保存", filter: "絞り込み…",
      nothing: "ありません", unknown: "不明", actions: "できること", raw: "元のデータ", copied: "コピーしました", opened: "端末を開きました。端末で答えてください。",
      settingsAt: "いま使っている設定", reason: "理由", answer: "答え", note: "補足（任意）", problems: "設定の問題", look: "表示", layouts: "レイアウト", keys: "キー", file: "ファイル", ext: "拡張",
      density: "密度", comfortable: "ゆったり", compact: "詰める", accent: "アクセント色", scale: "文字の大きさ", locale: "言語", seconds: "更新の間隔（秒）", start: "最初に開くレイアウト",
      layout: "レイアウト", title: "見出し", about: "何をするタブか（一行）", columns: "列数", panel: "パネル", span: "幅", rows: "高さ", add: "パネルを足す", newLayout: "新しいレイアウト", standardTitle: "目的別のタブを足せます", standardHint: "任せる・育てる・見守るなどのタブを足します。前の標準のままのタブだけを置き換え、あなたが変えたもの、作ったものは残します。", standardAdd: "足す", keptInShadow: "まだ影のままです。統制パックの条件", ruleOn: "影で試し始めました", ruleQueued: "まだ始まっていません。「あなたを待つこと」に残っています", del: "削除",
      saved: "保存しました", notSaved: "保存できません", name: "名前", up: "上へ", down: "下へ", preview: "配置", surface: "質問に答える拡張",
      noSurface: "（なし：拡張の質問は端末で答えます）", extPanels: "拡張のパネル", extViews: "表示スクリプト", fileHint: "コメントは残ります。保存の前に検査します。",
      confirm: "確認", go: "移動", terminalCmd: "端末で実行するコマンド", deleteLayout: "このレイアウトを消しますか", searchCmd: "コマンドを入力…",
      switchTo: "レイアウト", compartmentFilter: "コンパートメントで絞る", kbd: "キー", cmd: "コマンド",
      panelJump: "パネルへ移動", secLayout: "レイアウト", secCompartment: "コンパートメント", secPanel: "パネル", secSettings: "設定", secKit: "キット", secAction: "操作", secRow: "画面の項目",
      noMatches: "見つかりません", paletteHint: "↑↓ で選び Enter で実行", helpMove: "移動", helpPanel: "パネル", helpApp: "画面",
      cmdAct: "行やカードの最初の操作", cmdSearch: "パネルを絞り込む", cmdFocusNext: "次のパネルへ", cmdFocusPrev: "前のパネルへ", cmdDrawerClose: "引き出しを閉じる", cmdCompartment: "コンパートメントで絞る",
      openSettingsFor: "設定を開く", noCompartments: "コンパートメントはまだありません", noCompartmentsHint: "作業の領域を作ると、ここに並びます", makeOne: "作る",
      clearFilter: "絞り込みを消す", filterRows: (n, total) => `${n}/${total}`,
      keyNeeded: "このコンソールは鍵つきのアドレスで開きます", keyWrong: "鍵が合いません",
      keyWhy: "この画面は、この機械の人だけが使えるように、起動のたびに違う鍵をアドレスに載せます。鍵は # の後ろにあるので、ネットワークには送られません。",
      keyHow1pre: "端末で ", keyHow1post: " を起動（または起動し直し）ます",
      keyHow2: "表示される http://127.0.0.1:<番号>/#k=… というアドレスを、そのままブラウザで開きます",
      keyWrongHint: "コンソールを起動し直すと鍵は変わります。古いアドレスやブックマークでは開けません。起動している端末に出ている新しいアドレスを使ってください。",
      keyPaste: "鍵つきのアドレス（または鍵だけ）を貼って開くこともできます", keyOpen: "開く", keyBad: "鍵の形ではありません（16進数の鍵だけ、または #k= を含むアドレスを貼ってください）",
      operator: "運用者のファイル", acting: "あなたとして操作できます", actingFor: (n) => `あなたとして操作できます（あと ${n} 分）`, actingUntil: (t) => `${t} まで。続けるには端末で cpt-console gui を起動し直します`, actingEnded: "操作の許可が切れました", actingEndedHint: "見るだけになりました。端末で cpt-console gui を起動し直すと、また操作できます", viewOnly: "見るだけ", viewOnlyHint: "端末で cpt-console gui を起動すると、この画面から承認・判定・回答ができます",
      accept: "承認する", pick: "ファイルを選ぶ", newFile: "新しいファイル（ext/x.toml など）", allAccepted: "承認どおりです", done: "済みました", working: "実行中", required: "必須です",
      llms: "LLM・モデル", compartments2: "コンパートメント", contracts: "LLM の契約（connections.toml）", builtinLlm: "組み込み（設定は契約を作って）", agent: "エージェント",
      defModel: "既定のモデル", allowedModels: "使ってよいモデル（カンマか改行区切り。空なら制限なし）", effort: "既定のエフォート", newContract: "新しい契約", contractName: "契約の名前（例: b-sonnet）",
      remove: "外す", detected: "この機械で見つかった LLM", addToConn: "契約に足す", inConn: "定義済み", notUsable: "cpt run ではまだ使えません", windows: "コンテクストの窓（models.toml）",
      modelId: "モデル ID（末尾 * で前方一致）", context: "コンテクスト（トークン）", output: "出力（トークン）", yours: "あなたの設定", builtinTable: "cpt の表", savedOn: "保存しました。有効になりました", needAccept: "保存しました。承認すると有効になります。",
      waitsWhy: { unaccepted: "まだ承認していない変更の上に保存したため、内容を確かめてください。", changed: "保存の間にほかのプログラムがファイルを書いたため、内容を確かめてください。", guards: "AI の制限を決めるファイルなので、内容を確かめてから有効にします。", look: "注意が要る内容があるので、確かめてから有効にします。", "not-shown": "変わったところを全部は示せないため、自動では有効にしませんでした。", failed: "有効にできませんでした" },
      partly: (names) => `途中で止まりました。書けたもの：${names}`, opSave: "保存すると有効になります。ほかの人やプログラムが書いた変更と重なるときや、注意が要る内容のときは、承認を待ちます。", kits: "キット", noVoice: "押して話すは未登録です（設定 › 音声・機器）", set_home: "ホーム", set_ai: "AI（LLM・モデル）", set_compartments: "コンパートメント", set_devices: "音声・機器", set_look: "見た目", set_layouts: "レイアウト", set_keys: "キー", set_operator: "運用者のファイル", set_file: "console.toml", set_ext: "拡張",
      compartment: "コンパートメント", allow: "使ってよいもの（allow）", roles: "役割（role）", roleName: "名前", roleLlms: "使う LLM（空欄=制限なし）", roleConns: "使う接続（空欄=制限なし）",
      roleWrite: "書けるフォルダ（空欄=制限なし）", roleShell: "シェル", roleInstr: "最初に渡す指示のファイル", addRole: "役割を足す", rawLabel: "ラベルを直接編集", other: "そのほか（直接編集で）",
      noAct: "選んだ行にできることはありません（↑↓で行を選び、a で最初の操作）",
      labelSaved: "ラベルを書きました（監査ログに残ります）", unset: "（なし）", month: "月", week: "週", listView: "一覧", today: "今日", prev: "前へ", next: "次へ", ahead: "これから", view: "表示",
      when: "いつ", ends: "終わり", noteWord: "メモ", timeOptional: "時刻（任意）", style: "デザイン", styleHint: "Kyberion のデザインスタイル（KDS）", accentHint: "既定（#2f6fed）ならスタイルの色のまま", behaviour: "動き",
      allowMore: "そのほか（ホスト名など、カンマ区切り）", allowHint: "このコンパートメントの作業が使ってよい LLM・接続・ホスト", rolesHint: "役割ごとに、使えるものと書ける場所を allow より狭めます",
      triageBtn: (n) => `⚡ 判断待ち ${n}`, runningBtn: (n) => `実行中 ${n}`, requestBtn: "＋ 依頼",
      gadget: "小窓（手前に置ける小さな窓）", triageCmd: "判断待ちを順番に処理（トリアージ）", requestCmd: "新しい依頼・予定・課題を作る",
      notifyOn: "デスクトップ通知: ON（判断待ちが増えたときに通知）", notifyOff: "デスクトップ通知: OFF",
      notifyBlocked: "ブラウザ設定で通知がブロックされています", notifyNew: (n) => `判断待ちが ${n} 件あります`,
      notifyBody: "クリックしてトリアージを開きます",
      attentionUnaccepted: (files) => `承認待ちの設定変更があります: ${files}`,
      attentionWaiting: (n) => `現在 ${n} 件の判断待ちがあります`,
      attentionOpenTriage: "順番に判断する (q)", attentionAccept: "設定を確認・承認",
      relNow: "たった今", relMin: (m) => `${m}分前`, relHour: (h) => `${h}時間前`, relDay: (d) => `${d}日前`,
      holdsBtn: (n) => `⏸ 保留 ${n}`, laneIdle: "なし",
      viewAsTable: "表", viewAsCards: "カード", triageShort: "⚡ 順番に判断",
      memoHint: "回答やメモを入力", memoKeys: "（Ctrl / ⌘ + Enter で回答）", quickReplyPh: "そのまま入力して Enter で送信…", quickSend: "送信", withNote: "補足つき…",
      whyLabel: "理由:", impactLabel: "影響:", waitingChip: (t) => `${t}待ち`, },
    en: { all: "All", compartments: "Compartments", refresh: "Refresh", pause: "Pause updates", resume: "Resume updates", paused: "paused", updated: "updated", live: "live", liveHint: "Panels read again as soon as something changes (cpt's record is followed)",
      settings: "Settings", theme: "Theme", palette: "Commands", help: "Keys", close: "Close", cancel: "Cancel", ok: "Run", save: "Save", filter: "Filter…",
      nothing: "Nothing", unknown: "Unknown", actions: "Actions", raw: "Raw data", copied: "Copied", opened: "A terminal opened: answer there.",
      settingsAt: "The settings in use", reason: "Reason", answer: "Answer", note: "Note (optional)", problems: "Settings problems", look: "Look", layouts: "Layouts", keys: "Keys", file: "File", ext: "Extensions",
      density: "Density", comfortable: "Comfortable", compact: "Compact", accent: "Accent", scale: "Text size", locale: "Language", seconds: "Refresh every (s)", start: "Layout shown first",
      layout: "Layout", title: "Title", about: "What it is for (one line)", columns: "Columns", panel: "Panel", span: "Width", rows: "Height", add: "Add a panel", newLayout: "New layout", standardTitle: "Tabs by purpose are available", standardHint: "Adds Delegate, Grow, Watch and the like. Only tabs still as they were shipped are replaced; what you changed or made stays.", standardAdd: "Add them", keptInShadow: "Still in the shadow, by a control pack", ruleOn: "The rule now records in the shadow", ruleQueued: "Not started yet; it is in your queue", del: "Delete",
      saved: "Saved", notSaved: "Not saved", name: "Name", up: "Up", down: "Down", preview: "Arrangement", surface: "Extension that answers questions",
      noSurface: "(none: extensions' questions are answered at the terminal)", extPanels: "Extension panels", extViews: "View scripts", fileHint: "Comments are kept. Checked before it is saved.",
      confirm: "Confirm", go: "Go", terminalCmd: "Command run in the terminal", deleteLayout: "Delete this layout?", searchCmd: "Type a command…",
      switchTo: "Layout", compartmentFilter: "Show compartment", kbd: "Key", cmd: "Command",
      panelJump: "Go to panel", secLayout: "Layouts", secCompartment: "Compartments", secPanel: "Panels", secSettings: "Settings", secKit: "Kits", secAction: "Actions", secRow: "On screen",
      noMatches: "Nothing matches", paletteHint: "arrows pick, Enter runs", helpMove: "Moving", helpPanel: "Panels", helpApp: "The console",
      cmdAct: "The row's or card's first action", cmdSearch: "Filter the panel", cmdFocusNext: "Next panel", cmdFocusPrev: "Previous panel", cmdDrawerClose: "Close the drawer", cmdCompartment: "Show one compartment",
      openSettingsFor: "Open the settings", noCompartments: "No compartment yet", noCompartmentsHint: "Make a compartment and it is listed here", makeOne: "Make one",
      clearFilter: "Clear the filter", filterRows: (n, total) => `${n}/${total}`,
      keyNeeded: "This console opens with the key in its address", keyWrong: "The key does not match",
      keyWhy: "So that only the person on this machine can use it, the console carries a fresh key in its address on every start. The key sits after #, so it is never sent to the network.",
      keyHow1pre: "Start (or restart) ", keyHow1post: " at a terminal",
      keyHow2: "Open the address it prints, http://127.0.0.1:<port>/#k=…, as it is",
      keyWrongHint: "The key changes when the console restarts. An old address or bookmark cannot open it: use the new address in the terminal it runs in.",
      keyPaste: "You can also paste the keyed address (or the key alone)", keyOpen: "Open", keyBad: "Not a key (paste the hex key alone, or an address containing #k=)",
      operator: "Operator's files", acting: "Acting for you", actingFor: (n) => `Acting as you (${n} min left)`, actingUntil: (t) => `Until ${t}. To go on, start cpt-console gui again at a terminal`, actingEnded: "The right to act has ended", actingEndedHint: "This page only shows now. Start cpt-console gui again at a terminal to act from it", viewOnly: "View only", viewOnlyHint: "Start cpt-console gui at a terminal to accept, review and answer from here",
      accept: "Accept", pick: "Pick a file", newFile: "New file (ext/x.toml, ...)", allAccepted: "As accepted", done: "Done", working: "Working", required: "needed",
      llms: "LLMs & models", compartments2: "Compartments", contracts: "LLM contracts (connections.toml)", builtinLlm: "Built in (make a contract to set it)", agent: "Agent",
      defModel: "Default model", allowedModels: "Models it may use (comma or line separated; empty: any)", effort: "Default effort", newContract: "New contract", contractName: "Contract name (b-sonnet, ...)",
      remove: "Remove", detected: "LLMs found on this machine", addToConn: "Add as a contract", inConn: "defined", notUsable: "not usable by cpt run yet", windows: "Context windows (models.toml)",
      modelId: "Model id (trailing * covers versions)", context: "Context (tokens)", output: "Output (tokens)", yours: "Yours", builtinTable: "cpt's table", savedOn: "Saved, and in effect", needAccept: "Saved. It applies once you accept it.",
      waitsWhy: { unaccepted: "It was saved over a change nobody accepted yet: look at what is there.", changed: "Something else wrote the file meanwhile: look at what is there.", guards: "This file sets limits on what AI may do, so look at the change before it applies.", look: "Part of it deserves a look before it applies.", "not-shown": "Not every difference can be shown, so it was not put in effect by itself.", failed: "It could not be put in effect" },
      partly: (names) => `It stopped half-way. Written so far: ${names}`, opSave: "Saving puts it in effect. It waits for your accept when it is over a change someone else made, or when it deserves a second look.", kits: "Kits", noVoice: "Push-to-talk is not registered (Settings › Voice & devices)", set_home: "Home", set_ai: "AI (LLMs, models)", set_compartments: "Compartments", set_devices: "Voice & devices", set_look: "Look", set_layouts: "Layouts", set_keys: "Keys", set_operator: "Operator's files", set_file: "console.toml", set_ext: "Extensions",
      compartment: "Compartment", allow: "What it may use (allow)", roles: "Roles", roleName: "Name", roleLlms: "LLMs (empty: no limit)", roleConns: "Connections (empty: no limit)",
      roleWrite: "Folders it writes (empty: no limit)", roleShell: "Shell", roleInstr: "Instructions file", addRole: "Add a role", rawLabel: "Edit the label directly", other: "Others (edit directly)",
      noAct: "Nothing to do on the focused row (arrows pick a row, a runs its first action)",
      labelSaved: "The label is written (recorded in the audit log)", unset: "(none)", month: "Month", week: "Week", listView: "List", today: "Today", prev: "Previous", next: "Next", ahead: "Ahead", view: "View",
      when: "When", ends: "Ends", noteWord: "Note", timeOptional: "Time (optional)", style: "Design", styleHint: "Kyberion's design style (KDS)", accentHint: "The default (#2f6fed) keeps the style's color", behaviour: "Behaviour",
      allowMore: "Others (hosts, ..., comma separated)", allowHint: "The LLMs, connections and hosts this compartment's work may use", rolesHint: "Each role narrows what it may use and write, within allow",
      triageBtn: (n) => `⚡ ${n} waiting`, runningBtn: (n) => `${n} running`, requestBtn: "+ Request",
      gadget: "Gadget (a small window that stays in front)", triageCmd: "Fast-Triage waiting decisions", requestCmd: "New request / drop / agenda / issue",
      notifyOn: "Desktop notifications: ON (alerts when waiting items arrive)", notifyOff: "Desktop notifications: OFF",
      notifyBlocked: "Notifications are blocked by your browser", notifyNew: (n) => `${n} items waiting for your decision`,
      notifyBody: "Click to open Fast-Triage",
      attentionUnaccepted: (files) => `Unaccepted settings changes: ${files}`,
      attentionWaiting: (n) => `${n} decisions are waiting for you`,
      attentionOpenTriage: "Triage now (q)", attentionAccept: "Review & accept",
      relNow: "just now", relMin: (m) => `${m}m ago`, relHour: (h) => `${h}h ago`, relDay: (d) => `${d}d ago`,
      holdsBtn: (n) => `⏸ ${n} held`, laneIdle: "None",
      viewAsTable: "Table", viewAsCards: "Cards", triageShort: "⚡ Triage",
      memoHint: "Reply or paste notes", memoKeys: " (Ctrl / ⌘ + Enter)", quickReplyPh: "Type a quick reply and press Enter…", quickSend: "Send", withNote: "With note…",
      whyLabel: "Why:", impactLabel: "Effect:", waitingChip: (t) => `waiting ${t}`, },
  };
let T = WORDS.ja;

// ---------------------------------------------------------------- state
const S = { desc: null, layout: null, compartment: null, paused: false, frames: [], focus: -1, timers: [], themeOverride: null, pulse: null, lastWaiting: null };
let gadgetMod = null;
const gadget = () => gadgetMod?.gadget();
let triageModP = null, reviewModP = null, requestModP = null;
const triageMod = () => (triageModP = triageModP || import("/triage.js"));
const reviewMod = () => (reviewModP = reviewModP || import("/review.js"));
const requestMod = () => (requestModP = requestModP || import("/request.js"));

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
const fmtRelative = (s) => {
  if (!s) return "—";
  const d = new Date(typeof s === "number" && s < 1e11 ? s * 1000 : s);
  if (isNaN(d)) return String(s);
  const diff = Date.now() - d.getTime();
  if (diff < 0 || diff >= 7 * 86400 * 1000) return fmtTime(s);
  const mins = Math.floor(diff / 60000);
  if (mins < 1) return T.relNow;
  if (mins < 60) return T.relMin(mins);
  if (mins < 1440) return T.relHour(Math.floor(mins / 60));
  return T.relDay(Math.floor(mins / 1440));
};
const fmtTokens = (n) => n == null ? "—" : n >= 1e6 ? (n / 1e6).toFixed(1) + "M" : n >= 1e3 ? Math.round(n / 1e3) + "k" : String(n);
const plain = (v) => v == null ? "" : typeof v === "object" ? JSON.stringify(v) : String(v);
cells.set("text", (v) => v == null || v === "" ? "—" : plain(v));
cells.set("code", (v) => v == null || v === "" ? "—" : h("code", { class: "mono", text: String(v) }));
cells.set("badge", (v, _r, colKey) => v == null || v === "" ? "—" : badgeEl(v, undefined, colKey === "compartment"));
cells.set("time", (v) => h("time", { datetime: v || undefined, title: fmtTime(v), text: fmtRelative(v) }));
cells.set("number", (v) => v == null ? "—" : typeof v === "number" ? v.toLocaleString() : String(v));
cells.set("money", (v) => typeof v === "number" ? amount(v) : T.unknown);
cells.set("tokens", (v) => fmtTokens(v));
const meter = (v, tone) => h("span", { class: "meter" }, h("i", {}, h("b", { "data-tone": tone, style: { width: Math.min(100, v * 100).toFixed(0) + "%" } })), `${Math.round(v * 100)}%`);
cells.set("ratio", (v) => {
  if (typeof v !== "number") return "—";
  return meter(v, v >= 0.9 ? "danger" : v >= 0.75 ? "warning" : "success");
});
// A share the row judges (high may be good): the bar never colors it by its height.
cells.set("rate", (v, row) => typeof v !== "number" ? "—" : meter(v, { bad: "danger", warn: "warning" }[row?.tone] || "neutral"));
const cell = (kind, v, row, colKey) => (cells.get(kind) || cells.get("text"))(v, row, colKey);

// ---------------------------------------------------------------- views
// What a row, an item or a card offers, for the "act" key (its first action).
const ACTS = new WeakMap();
const remember = (el, actions, ctx) => { if (actions && actions.length) { ACTS.set(el, { actions, ctx }); el.dataset.acts = "1"; } };
const emptyEl = (text) => kb("ui:empty-state", { title: text || T.nothing });
// A panel's filter: every word must be in the row (order free), as the tables of Linear or
// Notion narrow theirs. "review acme" keeps the rows that carry both.
const filtered = (list, q, text) => {
  const tokens = (q || "").toLowerCase().split(/\s+/).filter(Boolean);
  if (!tokens.length) return list;
  return list.filter((x) => { const t = text(x).toLowerCase(); return tokens.every((tk) => t.includes(tk)); });
};

const INLINE_CHOICE_JA = { yes: "はい (yes)", no: "いいえ (no)", accept: "受け入れる", rework: "差し戻す", reject: "却下", approve: "承認", deny: "拒否", agree: "同意", disagree: "不同意", apply: "適用する" };
const INLINE_CHOICE_EN = { yes: "Yes (yes)", no: "No (no)", accept: "Accept", rework: "Rework", reject: "Reject", approve: "Approve", deny: "Deny", agree: "Agree", disagree: "Disagree", apply: "Apply" };
const inlineChoiceLabel = (v) => (S.desc?.config.locale === "en" ? INLINE_CHOICE_EN[v] : INLINE_CHOICE_JA[v]) || v;

function waitToneOf(s) {
  if (!s) return null;
  const d = new Date(typeof s === "number" && s < 1e11 ? s * 1000 : s);
  if (isNaN(d)) return null;
  const mins = Math.max(0, Math.floor((Date.now() - d.getTime()) / 60000));
  const label = mins < 1 ? T.relNow : mins < 60 ? `${mins}m` : mins < 1440 ? `${Math.floor(mins / 60)}h` : `${Math.floor(mins / 1440)}d`;
  return { text: T.waitingChip(label), tone: mins >= 120 ? "danger" : mins >= 30 ? "warning" : "neutral", title: fmtTime(s) };
}

// A free reply to a session is input, not a disposition of a Work or ledger issue.
// `keys`: whether Ctrl/⌘+Enter sends it (not in the gadget, where a stray key must not).
function memoReply(item, act, submit, drafts, keys = true) {
  const q = item.detail;
  if (q?.kind !== "answer" || !q.from?.startsWith("run:") || q.person_only || q.decides ||
      act?.kind !== "person" || act.confirm || act.argv?.[0] !== "queue" || act.argv[1] !== "answer" ||
      act.argv[2] !== q.id || act.fields?.length !== 1 || act.fields[0].name !== "word" ||
      act.fields[0].kind !== "textarea") return null;
  // Keep only mounted questions in the panel or the current triage dialog.
  const key = JSON.stringify([q.compartment, q.id, q.created, q.from, q.title, q.carries, act.argv, act.fields]);
  if (drafts.has(key)) return drafts.get(key);
  const input = h("textarea", { class: "kb-input q-card-quick", rows: 3, "aria-label": act.label,
    placeholder: T.memoHint + (keys ? T.memoKeys : ""), autocomplete: "off" });
  const send = btn(act.label, "primary", async () => {
    const word = input.value.trim();
    if (!word) { input.focus(); return; }
    send.disabled = input.readOnly = true;
    const answered = await submit(act, { word });
    if (answered) {
      input.value = "";
      drafts.delete(key);
    } else {
      send.disabled = input.readOnly = false;
    }
  }, { small: true });
  if (keys) input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && !e.isComposing && !e.repeat) {
      e.preventDefault(); e.stopPropagation(); send.click();
    }
  });
  const row = h("div", { class: "q-card-acts memo-reply" }, input, send);
  drafts.set(key, row);
  return row;
}

function drawDecisionCards(el, rows, columns, ctx) {
  const sendInline = async (act, input, btnEl) => {
    if (btnEl) btnEl.disabled = true;
    const r = await post(act, input);
    if (btnEl) btnEl.disabled = false;
    if (r) { toast(`${T.done}: ${r.done || act.label}`); closeDrawer(); refreshAll(); }
    return !!r;
  };
  const cards = rows.map((r) => {
    const acts = r.actions || [];
    const brief = acts.find((a) => a.brief)?.brief;
    const comp = plain(r.cells.compartment);
    const what = plain(r.cells.what);
    const auto = plain(r.cells.automation);
    const from = plain(r.cells.from);
    const wait = waitToneOf(r.cells.created || brief?.since);
    const summary = brief?.summary || plain(r.cells.title) || r.key;

    const topMeta = [
      comp ? badgeEl(comp, "info", true) : null,
      what ? badgeEl(what) : null,
      auto ? badgeEl(auto, "neutral", true) : null,
      from ? h("code", { class: "mono q-card-from", text: from }) : null,
      wait ? h("span", { class: "wait-chip", "data-tone": wait.tone, title: wait.title, style: { "margin-left": "auto" } }, `⏱ ${wait.text}`) : null,
    ].filter(Boolean);

    const reasons = [];
    if (brief?.why) reasons.push(h("div", { class: "q-card-note" }, h("span", { class: "q-card-k", text: T.whyLabel }), h("span", { text: brief.why })));
    if (brief?.impact) reasons.push(h("div", { class: "q-card-note" }, h("span", { class: "q-card-k", text: T.impactLabel }), h("span", { text: brief.impact })));

    const usable = acts.filter((a) => a.kind !== "copy");
    const actRow = h("div", { class: "q-card-acts" });
    const revAct = usable.find((a) => a.kind === "review");
    if (revAct) {
      actRow.append(btn(revAct.label, "primary", () => doAction(revAct, { ...ctx, detail: r.detail }), { small: true }));
      const nextAct = usable.find((a) => a !== revAct);
      if (nextAct) actRow.append(btn(nextAct.label, "secondary", () => doAction(nextAct, { ...ctx, detail: r.detail }), { small: true }));
    } else if (usable.length) {
      const primary = usable[0];
      const memo = memoReply(r, primary, sendInline, ctx.drafts ??= new Map());
      if (memo) {
        actRow.append(memo);
      } else if (r.detail?.decides) {
        actRow.append(btn(primary.label, "primary", () => doAction(primary, { ...ctx, detail: r.detail }), { small: true }));
      } else if (primary.kind === "answer" && (primary.options || []).length && primary.options.length <= 4) {
        primary.options.forEach((o, i) => {
          const b = btn(inlineChoiceLabel(o), i === 0 ? "primary" : "secondary", () => sendInline(primary, { word: o, note: "" }, b), { small: true });
          actRow.append(b);
        });
        actRow.append(btn(T.withNote, "ghost", () => doAction(primary, { ...ctx, detail: r.detail }), { small: true }));
      } else if (primary.kind === "person") {
        const reqFields = (primary.fields || []).filter((f) => f.required);
        if (!reqFields.length) {
          const b = btn(primary.label, "primary", () => sendInline(primary, {}, b), { small: true });
          actRow.append(b);
        } else if (reqFields.length === 1 && reqFields[0].kind === "choice" && (reqFields[0].options || []).length <= 4) {
          const cf = reqFields[0];
          cf.options.forEach((o, i) => {
            const b = btn(inlineChoiceLabel(o), i === 0 ? "primary" : "secondary", () => sendInline(primary, { [cf.name]: o }, b), { small: true });
            actRow.append(b);
          });
          actRow.append(btn(T.withNote, "ghost", () => doAction(primary, { ...ctx, detail: r.detail }), { small: true }));
        } else if (reqFields.length === 1 && (reqFields[0].kind === "textarea" || reqFields[0].kind === "text")) {
          const rf = reqFields[0];
          const inp = h("input", { type: "text", class: "kb-input q-card-quick", placeholder: T.quickReplyPh, "aria-label": rf.label });
          const sb = btn(T.quickSend, "primary", () => {
            const val = inp.value.trim();
            if (!val) { inp.focus(); return; }
            sendInline(primary, { [rf.name]: val }, sb);
          }, { small: true });
          inp.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); sb.click(); } });
          actRow.append(inp, sb, btn(T.withNote, "ghost", () => doAction(primary, { ...ctx, detail: r.detail }), { small: true }));
        } else {
          actRow.append(btn(primary.label, "primary", () => doAction(primary, { ...ctx, detail: r.detail }), { small: true }));
        }
      } else if (primary.kind === "answer") {
        const inp = h("input", { type: "text", class: "kb-input q-card-quick", placeholder: T.quickReplyPh, "aria-label": primary.label });
        const sb = btn(T.quickSend, "primary", () => {
          const val = inp.value.trim();
          if (!val) { inp.focus(); return; }
          sendInline(primary, { word: val, note: "" }, sb);
        }, { small: true });
        inp.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); sb.click(); } });
        actRow.append(inp, sb, btn(T.withNote, "ghost", () => doAction(primary, { ...ctx, detail: r.detail }), { small: true }));
      } else {
        usable.slice(0, 2).forEach((a, i) => actRow.append(btn(a.label, i === 0 ? "primary" : "secondary", () => doAction(a, { ...ctx, detail: r.detail }), { small: true })));
      }
    }

    const card = h("article", { class: "q-card", tabindex: 0, "data-tone": r.tone || undefined },
      topMeta.length ? h("div", { class: "q-card-meta" }, topMeta) : null,
      h("div", { class: "q-card-title", text: summary }),
      reasons.length ? h("div", { class: "q-card-reasons" }, reasons) : null,
      actRow.childNodes.length ? actRow : null);
    card.addEventListener("click", (e) => { if (!e.target.closest("button, a, input, textarea")) openDetail(r, columns, ctx); });
    card.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target === card) openDetail(r, columns, ctx); });
    remember(card, r.actions, { ...ctx, detail: r.detail });
    return card;
  });
  el.append(h("div", { class: "q-cards" }, cards));
}

views.set("table", (el, v, ctx) => {
  if (v.explore && v.rows.length) return drawExplore({ h, en: S.desc?.config.locale === "en", keep: (rows) => queried(rows, ctx), drawTable }, el, v, ctx);
  drawTable(el, v, ctx);
});
const queried = (rows, ctx) => filtered(rows, ctx.query, (r) => Object.values(r.cells).map(plain).join(" "));
function drawTable(el, v, ctx, most = Infinity) {
  if (!v.rows.length) return el.append(emptyEl(v.empty));
  let rows = queried(v.rows.slice(), ctx);
  if (ctx.sort) {
    const { key, dir } = ctx.sort;
    const numeric = (ctx.frame?.spec.use === "answer_metrics" && key !== "compartment") || v.columns.some((c) => c.key === key && c.kind === "money");
    rows.sort((a, b) => {
      const x = a.cells[key], y = b.cells[key];
      if (numeric && (x == null || y == null)) return Number(x == null) - Number(y == null);
      if (numeric) return dir * (parseFloat(x) - parseFloat(y));
      return dir * (typeof x === "number" && typeof y === "number" ? x - y : plain(x).localeCompare(plain(y)));
    });
  }
  rows = rows.slice(0, most);
  if (!rows.length) return el.append(emptyEl());
  if (ctx.frame?.spec.use === "queue" && ctx.cardMode !== false) {
    return drawDecisionCards(el, rows, v.columns, ctx);
  }
  const hasActs = rows.some((r) => r.actions && r.actions.length);
  const right = (c) => ["number", "money", "tokens", "ratio", "rate"].includes(c.kind);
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
    tr.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target === tr) { e.preventDefault(); openDetail(r, v.columns, ctx); } });
    remember(tr, r.actions, ctx);
    tr.querySelectorAll("td").forEach((td, j) => {
      const c = v.columns[j];
      if (c) {
        if (["title", "goal", "prompt", "reason", "value", "subject"].includes(c.key)) td.classList.add("cell-wrap");
        const x = r.cells[c.key];
        td.replaceChildren(cell(c.kind, x, r, c.key));
        if (plain(x)) td.title = plain(x);
      } else { td.classList.add("cell-acts"); td.replaceChildren(rowActions(r.actions, { ...ctx, detail: r.detail }) || ""); }
    });
  });
  el.append(table);
}

views.set("tiles", (el, v) => {
  el.append(h("div", { class: "tiles" }, v.tiles.map((t) => {
    const metric = kb("ui:metric", { label: t.label, value: t.value == null ? "—" : t.value, description: t.hint || undefined, tone: TONE[t.tone] || undefined });
    const title = [t.label, t.value].filter((x) => x != null).join(": ");
    // A tile goes to the panel it counts when that is on this page, else where its action says.
    const here = t.panel ? S.frames.findIndex((f) => f.spec.use === t.panel) : -1;
    const go = here >= 0 ? () => setFocus(here) : t.go ? () => doAction(t.go) : null;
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
  el.append(kitList(items, "plain", (i) => i.title, (i) => [...(i.badges || []), i.subtitle].filter(Boolean).join(" · "), (i) => openItem(i, ctx), (i) => firstOf(i.actions) || (ctx.frame?.spec.use === "next" ? i.actions?.[0] : undefined)));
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
    h("section", { class: "lane", "data-tone": l.tone || undefined, "data-empty": String(!l.items.length), role: "listitem", "aria-label": `${l.title} ${l.items.length}` },
      h("div", { class: "lane-head" }, h("span", { class: "lane-dot", "aria-hidden": "true" }), h("span", { text: l.title }), h("span", { class: "count", text: String(l.items.length) })),
      h("div", { class: "lane-cards" }, l.items.length ? l.items.map((i) => {
        const a = firstOf(i.actions);
        const card = h("article", { class: "card", tabindex: 0, "data-tone": i.tone || undefined },
          h("div", { class: "card-title", text: i.title }),
          i.badges?.length ? h("div", { class: "card-badges" }, i.badges.map((b, bi) => badgeEl(b, undefined, bi === 0 && i.compartment === b))) : null,
          i.subtitle ? h("div", { class: "card-sub", text: i.subtitle }) : null,
          a ? h("div", { class: "card-acts" }, btn(a.label, a.tone === "bad" ? "danger" : a.tone === "ok" ? "primary" : "secondary", () => doAction(a, ctx), { small: true })) : null);
        card.addEventListener("click", (e) => { if (!e.target.closest("button, a")) openItem(i, ctx); });
        card.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target === card) openItem(i, ctx); });
        remember(card, i.actions, ctx);
        return card;
      }) : [h("div", { class: "lane-idle", text: T.laneIdle })])))));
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

function rowActions(actions, ctx) {
  const usable = (actions || []).filter((x) => x.kind !== "copy");
  if (!usable.length) return null;
  const shown = usable.slice(0, 2);
  if (shown.length === 1) {
    const a = shown[0];
    return btn(a.label, a.tone === "bad" ? "danger" : a.kind === "person" || a.kind === "review" ? "primary" : "secondary", () => doAction(a, ctx), { small: true });
  }
  return h("span", { class: "row-acts" }, shown.map((a, i) =>
    btn(a.label, a.tone === "bad" ? "danger" : i === 0 && (a.kind === "person" || a.kind === "review") ? "primary" : "secondary", () => doAction(a, ctx), { small: true })));
}
function firstAction(actions, ctx) {
  return rowActions(actions, ctx);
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
// The full sample list can be large. Render one page and keep raw text out of the drawer.
function answerSamples(detail) {
  const en = S.desc.config.locale === "en";
  const labels = en
    ? { answer: "Agent reply", escalate: "Escalated", failed: "Failed", correct: "Correct", incorrect: "Incorrect", appropriate: "Appropriate", unnecessary: "Unnecessary", uncertain: "Uncertain" }
    : { answer: "AI 回答", escalate: "引き継ぎ", failed: "実行失敗", correct: "正答", incorrect: "誤答", appropriate: "妥当", unnecessary: "不要", uncertain: "判定保留" };
  const title = en ? "Find a question or case" : "質問 ID・設問 ID で検索";
  const search = h("input", { type: "search", placeholder: title, "aria-label": title });
  const list = h("div"), count = h("span", { "aria-live": "polite" });
  const size = 20;
  let start = 0;
  let rows = detail.samples;
  const saved = new Map();
  const notice = h("p",{"aria-live":"polite"});
  const onSaved = (s, grade) => {
    saved.set(s,grade);
    notice.textContent = en ? "Reopen these results to refresh totals and priority." :
      "集計と優先確認は表示時点の内容です。最新の結果は詳細を開き直して確認できます。";
    draw();
    refreshAll();
  };
  const card = S.desc.person ? gradeCard({ h, api, en }, detail.samples, onSaved) : null;
  const regrade = (s) => card && s.outcome !== "failed" && btn(s.grade || saved.has(s) ? (en ? "Grade again" : "採点し直す") : (en ? "Grade" : "採点する"), "secondary", () => card.open(s), {small:true, "aria-label":(en ? "Grade " : "採点する ")+s.id});
  const prev = btn(en ? "Previous" : "前へ", "ghost", () => { start -= size; draw(); });
  const next = btn(en ? "Next" : "次へ", "ghost", () => { start += size; draw(); });
  const draw = () => {
    prev.disabled = start === 0;
    next.disabled = start + size >= rows.length;
    count.textContent = rows.length ? `${start+1}–${Math.min(start+size, rows.length)} / ${rows.length}` : "0";
    if (!rows.length) {
      list.replaceChildren(h("p", {}, en ? "No matches. Change the search or priority filter." : "該当なし。検索語や優先確認の絞り込みを変更してください。"));
      return;
    }
    list.replaceChildren(...rows.slice(start, start + size).map(s => {
      if (saved.has(s)) return h("div",{},h("strong",{},s.id + (en ? " · Saved · " : " · 保存済み · ") + labels[saved.get(s)]), regrade(s));
      const status = s.outcome === "failed" ? "" : labels[s.grade] || (en ? "Ungraded" : "未採点");
      const price = s.cost == null ? (en ? "Cost unknown" : "費用不明") : `${s.cost.toFixed(6)} ${detail.currency}`;
      const a = s.assessment || {};
      const reason = (en ? {stale:"Grading criteria changed", critical:"Critical", verify:"Verify", sample:"Spot check", handoff:"Check handoff"} :
        {stale:"採点条件が変更されました", critical:"重要", verify:"要確認", sample:"抜き取り", handoff:"引き継ぎ確認"})[a.review];
      const source = a.source === "program" ? (en ? "Automatic" : "自動採点") : a.source === "manual" ? (en ? "Manual" : "手動採点") : "";
      const proposal = a.proposed_by === "agent" ? (en ? "AI suggestion " : "AI 一次評価 ") + labels[a.proposed] :
        a.source === "manual" && a.proposed_by === "program" ? (en ? "Program " : "自動判定 ") + labels[a.proposed] : "";
      const title = [s.id, s.case || a.check_case, labels[s.outcome], status, source, proposal, reason].filter(Boolean).join(" · ");
      const reviewer = a.review_role && (en ? "Reviewer " : "一次評価役 ") + a.review_role;
      const combined = s.review_linked && (s.combined_cost == null ? (en ? "Review cost unknown" : "評価費用不明") :
        (en ? "With review " : "評価込み ") + s.combined_cost.toFixed(6) + " " + detail.currency);
      const info = [...s.roles, ...s.models, reviewer, price, combined].filter(Boolean).join(" / ");
      const replace = a.review === "stale" || s.grade === "uncertain";
      const label = replace ? (en ? "Copy replacement template" : "再採点用ひな形をコピー") :
        (en ? "Copy grading template" : "採点用ひな形をコピー");
      const copy = () => {
        const text = JSON.stringify({sample:s.sample, case:a.check_case || s.case || "", rubric:a.check_rubric || s.rubric || "", reviewer:"", evidence:"", grade:"uncertain"}, null, 2);
        doAction({kind:"copy", label, text});
      };
      return h("div", {}, h("strong", {}, title), h("p", {}, info),
        !card && replace && h("p", {}, en ? "Replace the existing entry for this sample in queue-grades.json." :
          "queue-grades.json の同じ sample の記録を置き換えてください。"),
        regrade(s),
        !card && (replace || !s.grade || a.source === "program") && s.outcome !== "failed" && btn(label, "secondary", copy, {small:true, "aria-label":label+" "+s.id}));
    }));
  };
  const priority = h("input", {type:"checkbox"});
  const filter = () => {
    const query = search.value.trim().toLowerCase();
    rows = detail.samples.filter(s => (!priority.checked || s.assessment?.priority) &&
      (!query || [s.id, s.case, s.assessment?.check_case].some(v => v?.toLowerCase().includes(query))));
    start = 0;
    draw();
  };
  priority.addEventListener("change", filter);
  search.addEventListener("input", filter);
  draw();
  const agreement = Object.entries(detail.review_agreement || {}).map(([route, result]) => {
    const who = route === "agent" ? "AI" : (en ? "Program" : "プログラム");
    return h("p", {}, en ? `${who} · Agreement with manual review ${result.agreed}/${result.compared} · False passes ${result.false_pass}` :
      `${who} · 手動採点との一致 ${result.agreed}/${result.compared} 件 · 見逃し ${result.false_pass} 件`);
  });
  const all = h("section", { class: "gr-all" }, !card && h("h3", {}, en ? "Questions" : "質問別の結果"), ...agreement,
    !card && callout("info", en ? "This console only shows" : "この画面は見るだけです", en ? "To read each question and grade it here, start cpt-console gui from a terminal and open the address it prints." :
      "質問と回答を読みながら採点するには、端末で cpt-console gui を起動し、表示されたアドレスを開いてください。"),
    notice, h("label", {}, priority, en ? "Priority only" : "優先確認のみ"), search, h("div", {class:"row"}, prev, count, next), list);
  return card ? [card.el, kb("ui:disclosure", { summary: `${en ? "Every question" : "質問別の結果"} (${detail.samples.length})` }, all)] : [all];
}
async function openDetail(r, columns, ctx) {
  if (ctx.frame?.spec.use === "answer_metrics" && Array.isArray(r.detail?.samples)) {
    const {samples, ...summary} = r.detail;
    return openDrawer(r.compartment, ...(samples.length ? answerSamples(r.detail) : []),
      kb("ui:disclosure", { summary: S.desc.config.locale === "en" ? "Totals" : "集計" }, kvEl(columns.map(c => [c.label, cell(c.kind, r.cells[c.key], r)]))), rawBlock(summary));
  }
  const actBrief = (r.actions || []).find((a) => a.brief)?.brief;
  const briefEl = actBrief ? (await triageMod()).renderDecisionBrief(E, actBrief) : null;
  openDrawer(String(r.cells[columns.find((c) => c.kind === "text")?.key] ?? r.key),
    briefEl,
    kvEl(columns.map((c) => [c.label, cell(c.kind, r.cells[c.key], r)])), actionsBlock(r.actions, { ...ctx, detail: r.detail }), rawBlock(r.detail));
}
async function openItem(i, ctx) {
  const actBrief = (i.actions || []).find((a) => a.brief)?.brief;
  const briefEl = actBrief ? (await triageMod()).renderDecisionBrief(E, actBrief) : null;
  openDrawer(i.title, briefEl, i.badges?.length ? h("div", { class: "row" }, i.badges.map((b) => badgeEl(b))) : null,
    i.subtitle ? kb("ui:text", { text: i.subtitle, variant: "muted" }) : null, actionsBlock(i.actions, { ...ctx, detail: i.detail }), rawBlock(i.detail));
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
    d.onkeydown = (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
        const primary = d.querySelector(".m-foot .kb-btn--primary, .m-foot .kb-btn--danger");
        if (primary) { e.preventDefault(); primary.click(); }
      }
    };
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
      try { await navigator.clipboard.writeText(a.text); toast(`${T.copied}${a.text.length > 80 || a.text.includes("\n") ? "" : `: ${a.text}`}`); } catch { await modal(a.label, kb("ui:code", { code: a.text }), [{ label: T.close, result: true }]); }
      return;
    case "go":
      closeDrawer();
      if (a.layout.startsWith("settings:")) return openSettings(a.layout.slice(9), a.filter || undefined);
      if (a.filter && a.filter.compartment) S.compartment = a.filter.compartment;
      showLayout(a.layout); return;
    case "open":
      closeDrawer();
      return run(a.command);
    case "rule": {
      const ok = await modal(a.label, [callout("info", a.confirm), kb("ui:text", { text: a.why, variant: "muted" })], [{ label: T.cancel, result: null, variant: "ghost" }, { label: a.label, variant: "primary", result: true }]);
      if (!ok) return;
      const r = await post(a);
      if (r) { if (r.applied) toast(T.ruleOn); else toast(`${T.ruleQueued}: ${r.why}`, "bad"); closeDrawer(); refreshAll(); }
      return;
    }
    case "review":
      closeDrawer();
      return openReview(a.compartment, a.work);
    case "person": {
      const accepts = a.argv?.[0] === "ext" && a.argv?.[1] === "accept";
      if (accepts) a = await (await import("/accept.js")).askAccept(E, a.note);
      if (!a) return;
      const v = accepts ? {} : await personForm(a, ctx);
      if (!v) return;
      const r = await post(a, v);
      if (r) {
        if (r.answer?.kept_in_shadow_by) toast(`${T.keptInShadow}: ${r.answer.kept_in_shadow_by}`, "bad");
        else toast(`${T.done}: ${r.done}`);
        closeDrawer();
        // ext accept changes what the server itself has loaded (extensions and the problems
        // shown in chrome), not only what panels would read.
        if (accepts) await reload(); else refreshAll();
      }
      return;
    }
    case "program": {
      const v = (a.fields && a.fields.length) || a.confirm ? await personForm(a, ctx) : {};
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
      const tm = await triageMod();
      const reason = field("ui:text-field", { label: a.ask || T.reason, required: true });
      const body = [a.brief ? tm.renderDecisionBrief(E, a.brief) : null, a.confirm ? callout("warning", a.confirm) : null, reason.el].filter(Boolean);
      const v = await modal(a.label, body, [{ label: T.cancel, result: null, variant: "ghost" }, { label: a.label, variant: "danger", value: () => reason.get().trim() || (reason.input?.focus(), undefined) }]);
      if (v) { const r = await post(a, { reason: v }); if (r) { toast(r.done); refreshAll(); } }
      return;
    }
    case "answer": {
      const tm = await triageMod();
      const loc = S.desc?.config.locale === "en" ? "en" : "ja";
      const choice = a.options && a.options.length ? field("ui:segmented", { label: T.answer, options: opts(a.options, a.options.map((o) => tm.choiceDisplay(loc, o))) }) : null;
      const note = field("ui:text-field", { label: T.note });
      const text = field("ui:textarea", { label: T.answer, rows: 6 });
      const body = [a.brief ? tm.renderDecisionBrief(E, a.brief) : null, ...(choice ? [choice.el, note.el] : [text.el])].filter(Boolean);
      const v = await modal(a.label, body, [{ label: T.cancel, result: null, variant: "ghost" }, { label: T.ok, variant: "primary",
        value: () => choice ? (choice.get() ? { word: choice.get(), note: note.get() } : undefined) : (text.get().trim() ? { word: text.get(), note: "" } : undefined) }]);
      if (v) { const r = await post(a, v); if (r) { toast(r.done); closeDrawer(); refreshAll(); } }
      return;
    }
  }
}

// ---------------------------------------------------------------- review of a Work's artifact
async function openReview(c, w) {
  try {
    const m = await reviewMod();
    await m.openReview(E, c, w);
  } catch (e) { toast(e.message, "bad"); }
}
// A small question over another dialog (that dialog stays open beneath).
function modalStack(title, body, value, ok) {
  const d = h("dialog", { class: "modal" });
  document.body.append(d);
  return new Promise((resolve) => {
    const done = (x) => { d.close(); d.remove(); resolve(x); };
    d.append(h("div", { class: "m-head" }, h("h2", { text: title })), h("div", { class: "m-body" }, body),
      h("div", { class: "m-foot" }, btn(T.cancel, "ghost", () => done(null)), btn(ok?.label || T.ok, ok?.variant || "primary", () => { const x = value(); if (x !== undefined) done(x); })));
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
  const d = pickField("date", { ...common, value: date || undefined });
  const t = pickField("time", { label: T.timeOptional, value: time || undefined });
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

// A field the person writes or picks (not a choice), by its kind.
function writtenField(f, common) {
  if (f.kind === "textarea") return field("ui:textarea", { rows: 4, ...common });
  if (f.kind === "datetime") return dateTimeField(f, common);
  if (f.kind === "date" || f.kind === "time") return pickField(f.kind, common);
  return field("ui:text-field", common);
}

// The form of a person's command: its fields, then what it does.
async function personForm(a, ctx) {
  const tm = await triageMod();
  const loc = S.desc?.config.locale === "en" ? "en" : "ja";
  const inputs = {};
  const body = [];
  if (a.brief) {
    const bEl = tm.renderDecisionBrief(E, a.brief);
    if (bEl) body.push(bEl);
  }
  if (a.confirm) body.push(callout(a.tone === "bad" ? "warning" : "info", a.confirm));
  for (const f of a.fields || []) {
    const common = { label: f.label, required: !!f.required, help: f.hint || undefined, value: f.value || (f.flag === "--tz" ? Intl.DateTimeFormat().resolvedOptions().timeZone : undefined) };
    let x;
    if (f.kind === "choice" && (f.options || []).length <= 5) {
      x = field("ui:segmented", { ...common, options: opts(f.options, f.options.map((o) => tm.choiceDisplay(loc, o))) });
    } else if (f.kind === "choice") {
      x = field("ui:select", { ...common, options: opts(f.options, f.options.map((o) => tm.choiceDisplay(loc, o))) });
    } else x = writtenField(f, common);
    inputs[f.name] = x;
    body.push(x.el);
    // For work review verdicts, render interactive Yes/No criteria checklist synced to `answer` field.
    if (f.name === "answer" && a.argv?.[0] === "work" && a.argv?.[1] === "review" && Array.isArray(ctx?.detail?.criteria) && ctx.detail.criteria.length) {
      const rm = await reviewMod();
      const cl = rm.renderCriteriaChecklist(E, ctx.detail.criteria, x);
      if (cl) body.push(cl);
    }
  }
  const msg = h("div", { class: "fmsg", role: "alert" });
  body.push(msg);
  const answer = () => {
    const out = {};
    for (const f of a.fields || []) {
      const v = String(inputs[f.name].get() ?? "").trim();
      if (f.required && !v) { msg.replaceChildren(callout("danger", `${f.label}: ${T.required}`)); inputs[f.name].input?.focus(); return undefined; }
      out[f.name] = v;
    }
    return out;
  };
  // Settings itself uses the page's one modal. A person's confirmation asked from it
  // (accepting extensions, for instance) must sit above it, not close it underneath.
  if ($("modal").open) return modalStack(a.label, body, answer, { label: a.label, variant: a.tone === "bad" ? "danger" : "primary" });
  return modal(a.label, body, [{ label: T.cancel, result: null, variant: "ghost" }, { label: a.label, variant: a.tone === "bad" ? "danger" : "primary", value: answer }]);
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
  const about = $("about");
  about.textContent = c.layout[S.layout]?.about || "";
  about.hidden = !about.textContent;
  $("side-title").textContent = T.compartments;
  const comp = (name, label) => h("li", {}, h("button", { type: "button", "data-comp": name || "", "aria-current": String(S.compartment === name), onclick: () => { S.compartment = name; drawChrome(); loadLayout(); } },
    h("span", { class: "dot" }), h("span", { class: "comp-name", text: label }), h("span", { class: "comp-badges" })));
  const compItems = [comp(null, T.all), ...S.desc.compartments.map((x) => comp(x, x))];
  // No compartment yet: the sidebar itself leads to making one, rather than sitting empty.
  if (!S.desc.compartments.length) compItems.push(h("li", { class: "side-empty" },
    h("div", { class: "side-empty-title", text: T.noCompartments }),
    h("div", { class: "side-empty-hint", text: T.noCompartmentsHint }),
    h("button", { type: "button", class: "kb-btn kb-btn--secondary kb-btn--sm", onclick: () => openSettings("compartments") }, T.makeOne)));
  $("compartments").replaceChildren(...compItems);
  $("side-foot").replaceChildren(h("div", { class: "side-root", text: S.desc.root }), h("div", { class: "side-root", title: T.settingsAt, text: S.desc.settings_file }), h("div", { class: "side-hint" }, h("kbd", { text: "ctrl+k" }), " ", T.palette));
  const p = $("problems");
  if (S.desc.problems.length) {
    p.hidden = false;
    const c = kb("ui:callout", { tone: "danger", title: T.problems, body: S.desc.problems.join("\n") });
    // One click goes where they are fixed (Apple HIG: an alert offers the way out, not
    // only the bad news).
    c.tabIndex = 0; c.setAttribute("role", "button"); c.style.cursor = "pointer"; c.title = T.openSettingsFor;
    c.addEventListener("click", () => openSettings("home"));
    c.addEventListener("keydown", (e) => { if (e.key === "Enter") openSettings("home"); });
    p.replaceChildren(c);
  } else p.hidden = true;
  $("btn-pause").setAttribute("aria-pressed", String(S.paused));
  $("btn-pause").title = S.paused ? T.resume : T.pause;
  if ($("btn-request")) $("btn-request").textContent = T.requestBtn;
  updateNotifyBtn();
  setStatus();
  drawVoice();
  renderPulse();
}

function updateNotifyBtn() {
  const b = $("btn-notify");
  if (!b) return;
  const on = localStorage.getItem("cpt-console-notify") === "1" && typeof Notification !== "undefined" && Notification.permission === "granted";
  b.setAttribute("aria-pressed", String(on));
  b.title = on ? T.notifyOn : T.notifyOff;
}

async function toggleNotify() {
  if (typeof Notification === "undefined") { toast(T.notifyBlocked, "bad"); return; }
  const currently = localStorage.getItem("cpt-console-notify") === "1";
  if (currently) {
    localStorage.setItem("cpt-console-notify", "0");
    updateNotifyBtn();
    toast(T.notifyOff);
    return;
  }
  const perm = Notification.permission === "granted" ? "granted" : await Notification.requestPermission();
  if (perm !== "granted") {
    localStorage.setItem("cpt-console-notify", "0");
    updateNotifyBtn();
    toast(T.notifyBlocked, "bad");
    return;
  }
  localStorage.setItem("cpt-console-notify", "1");
  updateNotifyBtn();
  toast(T.notifyOn);
}

async function loadPulse() {
  try {
    const q = S.compartment ? `&compartment=${encodeURIComponent(S.compartment)}` : "";
    const p = await api("GET", `/api/pulse?refresh=${refreshId()}${q}`);
    const prev = S.lastWaiting;
    S.pulse = p; S.pulseError = false;
    S.lastWaiting = p.waiting;
    renderPulse();
    if (prev !== null && p.waiting > prev && document.hidden && localStorage.getItem("cpt-console-notify") === "1" && typeof Notification !== "undefined" && Notification.permission === "granted") {
      const n = new Notification(T.notifyNew(p.waiting), { body: T.notifyBody });
      n.onclick = () => { window.focus(); openTriage(); n.close(); };
    }
  } catch { S.pulseError = true; /* pulse is best-effort; the gadget says it is old */ }
  gadget()?.changed();
}

function renderPulse() {
  const p = S.pulse;
  const bt = $("btn-triage"), bh = $("btn-holds"), br = $("btn-running");
  if (!p) {
    if (bt) bt.hidden = true;
    if (bh) bh.hidden = true;
    if (br) br.hidden = true;
    return;
  }
  if (bt) {
    bt.hidden = !p.waiting;
    bt.textContent = T.triageBtn(p.waiting);
  }
  if (bh) {
    bh.hidden = !p.holds;
    bh.textContent = T.holdsBtn(p.holds);
  }
  if (br) {
    br.hidden = !p.running;
    const lbl = br.querySelector(".pulse-label");
    if (lbl) lbl.textContent = T.runningBtn(p.running);
  }
  document.title = p.waiting > 0 ? `(${p.waiting}) cpt console` : "cpt console";
  document.querySelectorAll("#tabs .count[data-layout]").forEach((el) => {
    const n = p.by_layout?.[el.dataset.layout] || 0;
    el.hidden = !n;
    el.textContent = String(n);
    el.classList.toggle("hot", n > 0 && (p.hot_layouts || []).includes(el.dataset.layout));
  });
  document.querySelectorAll("#compartments button[data-comp]").forEach((btnEl) => {
    const c = btnEl.dataset.comp;
    const box = btnEl.querySelector(".comp-badges");
    if (!box) return;
    if (!c) {
      box.replaceChildren(...(p.waiting ? [h("span", { class: "count hot", text: String(p.waiting) })] : []));
      return;
    }
    const info = p.by_compartment?.[c];
    const badges = [];
    if (info?.running) badges.push(h("span", { class: "comp-dot-run", title: T.runningBtn(info.running) }));
    if (info?.waiting) badges.push(h("span", { class: "count hot", text: String(info.waiting) }));
    box.replaceChildren(...badges);
  });
  const strip = $("attention-strip");
  if (strip) {
    const items = [];
    if (p.unaccepted?.pending) {
      const c = callout("warning", T.attentionUnaccepted((p.unaccepted.files || []).join(", ")));
      c.append(h("div", { class: "row" }, btn(T.attentionAccept, "primary", () => openSettings("home"), { small: true })));
      items.push(c);
    } else if (p.waiting > 0 && S.layout !== "today") {
      const c = callout("info", T.attentionWaiting(p.waiting));
      c.append(h("div", { class: "row" }, btn(T.attentionOpenTriage, "primary", () => openTriage(), { small: true })));
      items.push(c);
    }
    strip.hidden = items.length === 0;
    strip.replaceChildren(...items);
  }
}
function setStatus() {
  $("status").textContent = (S.paused ? T.paused : S.lastUpdate ? `${T.updated} ${S.lastUpdate.toLocaleTimeString()}` : "") + (S.live && !S.paused ? ` · ${T.live}` : "");
  $("status").title = S.live ? T.liveHint : "";
  const who = $("who");
  if (who && S.desc) {
    // The person's right to act has an end: said before it comes, and when it has.
    const until = S.desc.person_until;
    const left = until ? Math.ceil((until * 1000 - Date.now()) / 60000) : null;
    if (S.desc.person && left !== null && left <= 0) { S.desc.person = false; S.desc.person_ended = true; reload().catch(() => {}); }
    const soon = S.desc.person && left !== null && left <= 30;
    who.replaceChildren(badgeEl(S.desc.person_ended ? T.actingEnded : !S.desc.person ? T.viewOnly : soon ? T.actingFor(left) : T.acting, S.desc.person_ended || soon ? "warning" : S.desc.person ? "success" : "neutral"));
    who.title = S.desc.person_ended ? T.actingEndedHint : !S.desc.person ? T.viewOnlyHint : until ? T.actingUntil(new Date(until * 1000).toLocaleString()) : "";
  }
}

function showLayout(name) {
  if (!S.desc.config.layout[name]) return toast(`no layout ${name}`, "bad");
  S.layout = name; S.focus = -1;
  history.replaceState(null, "", `?layout=${encodeURIComponent(name)}${S.compartment ? "&compartment=" + encodeURIComponent(S.compartment) : ""}`);
  drawChrome(); loadLayout();
}

// Go to the first of the panels `uses` there is: on this page, else on the first tab that
// shows it (tabs are the person's to name, so they are found by what they show).
function showPanel(...uses) {
  for (const u of uses) {
    const i = S.frames.findIndex((f) => f.spec.use === u);
    if (i >= 0) return setFocus(i);
    const n = layoutNames().find((x) => S.desc.config.layout[x].panel.some((p) => p.use === u));
    if (n) { showLayout(n); return setFocus(S.frames.findIndex((f) => f.spec.use === u)); }
  }
}

function loadLayout() {
  for (const t of S.timers) clearInterval(t);
  S.timers = [];
  const l = S.desc.config.layout[S.layout];
  const grid = $("grid");
  grid.style.setProperty("--cols", String(l.columns));
  // What the tab left was still reading is not waited for: the browser keeps only a few
  // connections to one address, and the new tab needs them.
  S.reads?.abort();
  S.reads = new AbortController();
  S.frames = l.panel.map((spec, i) => makeFrame(spec, i));
  grid.replaceChildren(...S.frames.map((f) => f.el));
  // What was seen last is there at once, dimmed and with its time, until the answer comes.
  for (const f of S.frames) { const k = kept.get(keptKey(f)); if (k) { f.data = k.data; sayWhen(f, k.at); renderFrame(f); } }
  refreshId(false, SHARE_TAB);
  S.frames.forEach((f) => loadPanel(f));
  loadPulse();
  // A panel still reading is not asked again (a slow machine would only fall further behind).
  S.frames.forEach((f) => { const sec = f.spec.refresh || S.desc.config.refresh.seconds; S.timers.push(setInterval(() => { if (!S.paused && !document.hidden && !f.pending) { refreshId(false, SHARE_TIMER); loadPanel(f); } }, sec * 1000)); });
  const baseSec = S.desc.config.refresh.seconds || 15;
  S.timers.push(setInterval(() => { if (!S.paused && (!document.hidden || gadget())) loadPulse(); }, baseSec * 1000));
}

function makeFrame(spec, index) {
  const title = h("h2", { text: spec.title || (S.desc.panels.find((p) => p.name === spec.use)?.title ?? spec.use) });
  const count = h("span", { class: "count", hidden: true });
  const hint = h("span", { class: "hint" });
  const when = h("span", { class: "when" });
  const body = h("div", { class: "panel-body" }, kb("ui:skeleton", { lines: 3, shape: "table" }));
  const filter = h("input", { class: "filter kb-input", type: "search", placeholder: T.filter, "aria-label": T.filter });
  const filterCount = h("span", { class: "filter-count", hidden: true });
  const filterWrap = h("div", { class: "filter-wrap", hidden: true }, filter, filterCount);
  // The magnifier in the head opens the filter even when few rows would keep it hidden;
  // it is there only for the views a filter understands (set in renderFrame).
  const filterBtn = h("button", { type: "button", class: "icon panel-filter-btn", "aria-label": T.filter, title: `${T.filter} (/)`, text: "⌕", hidden: true });
  const refresh = h("button", { type: "button", class: "icon", "aria-label": T.refresh, title: T.refresh, text: "⟳" });
  const headActs = h("span", { class: "head-acts" });
  const el = h("section", { class: "panel", "aria-labelledby": `p${index}`, style: { "grid-column": `span ${Math.min(spec.span, S.desc.config.layout[S.layout].columns)}`, "grid-row": `span ${spec.rows}` } },
    h("div", { class: "panel-head" }, title, count, hint, headActs, when, filterBtn, refresh), filterWrap, body);
  title.id = `p${index}`;
  const f = { spec, index, el, body, title, count, hint, when, filter, filterBtn, filterWrap, filterCount, filterForced: false, headActs, data: null, ctx: null };
  f.ctx = { query: "", sort: null, frame: f, rerender: () => renderFrame(f) };
  filter.addEventListener("input", () => { f.ctx.query = filter.value; renderFrame(f); });
  filter.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    e.stopPropagation();
    if (filter.value) { filter.value = ""; f.ctx.query = ""; renderFrame(f); }
    else { f.filterForced = false; renderFrame(f); filterBtn.focus(); }
  });
  filterBtn.addEventListener("click", () => {
    if (!filterWrap.hidden) { f.filterForced = false; filter.value = ""; f.ctx.query = ""; renderFrame(f); }
    else { f.filterForced = true; renderFrame(f); filter.focus(); }
  });
  refresh.addEventListener("click", () => loadPanel(f));
  el.addEventListener("focusin", () => setFocus(index, false));
  return f;
}

// The panels read at the same moment say so (one id a refresh): the server then asks cpt
// each question once for all of them. `anew`: from here on, nothing read before counts.
const pageId = crypto.randomUUID?.() || String(Math.random()).slice(2);
// `within` (ms): how old a refresh may be and still be joined. Reads that follow at once join
// what the last call settled.
const SHARE_TAB = 5000, SHARE_TIMER = 2000;
function refreshId(anew, within = 100) {
  const now = performance.now();
  if (anew || !S.refresh || now - S.refresh.at > within && now - S.refresh.used > 100) S.refresh = { at: now, n: (S.refresh?.n || 0) + 1 };
  S.refresh.used = now;
  return `${pageId}-${S.refresh.n}`;
}
// The last answer of each panel, by what it shows (its spec and the compartment filter).
const kept = new Map(), KEPT = 60;
const keptKey = (f) => JSON.stringify([f.spec, S.compartment]);
const sayWhen = (f, at) => { f.when.textContent = at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }); };

async function loadPanel(f) {
  f.body.classList.add("loading");
  // Reads of one panel can overlap (a first load and the read at `hello`): only the answer
  // to the last one asked is shown, so an older answer that comes later does not replace it.
  const asked = (f.asked = (f.asked || 0) + 1);
  const key = keptKey(f), signal = S.reads?.signal;
  f.pending = (f.pending || 0) + 1;
  const q = `refresh=${refreshId()}&layout=${encodeURIComponent(S.layout)}&index=${f.index}${S.compartment ? "&compartment=" + encodeURIComponent(S.compartment) : ""}`;
  try {
    const r = await api("GET", `/api/panel?${q}`, undefined, signal);
    kept.delete(key); kept.set(key, { data: r.panel, at: new Date() });
    if (kept.size > KEPT) kept.delete(kept.keys().next().value);
    if (S.frames[f.index] !== f) return; // the layout changed meanwhile
    if (f.asked !== asked) return;
    // Avoid interrupting an IME composition when the queue has not changed.
    if (f.body.contains(document.activeElement) && f.ctx.drafts?.size && JSON.stringify(f.data) === JSON.stringify(r.panel)) {
      f.body.classList.remove("loading");
      S.lastUpdate = new Date(); setStatus(); sayWhen(f, S.lastUpdate);
      return;
    }
    f.data = r.panel;
  } catch (e) {
    if (signal?.aborted || f.asked !== asked) return;
    f.data = { title: f.title.textContent, view: { type: "error", message: e.message } };
  } finally { f.pending--; }
  f.body.classList.remove("loading");
  S.lastUpdate = new Date(); setStatus(); sayWhen(f, S.lastUpdate);
  renderFrame(f);
}

function renderFrame(f) {
  const p = f.data; if (!p) return;
  f.title.textContent = p.title || f.title.textContent;
  f.hint.textContent = p.hint || ""; f.hint.title = p.hint || "";
  if (p.badge != null) { f.count.hidden = false; f.count.textContent = String(p.badge); f.count.classList.toggle("hot", p.badge > 0); } else f.count.hidden = true;
  const urgentPanel = p.badge > 0 && ["queue", "works", "rules", "loops", "holds", "extensions", "artifacts", "matters", "outside", "knowledge"].includes(f.spec.use);
  f.el.dataset.urgent = urgentPanel ? "true" : "false";
  const headButtons = (p.actions || []).map((a) => btn(a.label, a.tone === "bad" ? "danger" : "ghost", () => doAction(a, f.ctx), { small: true }));
  if (f.spec.use === "queue" && p.view.type === "table") {
    if (p.badge > 0) headButtons.unshift(btn(T.triageShort, "primary", () => openTriage(), { small: true }));
    if ((p.view.rows || []).length) {
      const cardsOn = f.ctx.cardMode !== false;
      headButtons.push(btn(cardsOn ? T.viewAsTable : T.viewAsCards, "ghost", () => { f.ctx.cardMode = !cardsOn; renderFrame(f); }, { small: true }));
    }
  }
  f.headActs.replaceChildren(...headButtons);
  const t = p.view.type;
  const filterable = ["table", "list", "timeline", "calendar", "board"].includes(t);
  f.filterBtn.hidden = !filterable;
  // Enough rows: the filter shows by itself. Fewer: the magnifier in the head still opens
  // it. Once hidden again (Esc, the button), the text and the query go with it.
  const auto = filterable && countOf(p.view) >= 8;
  f.filterWrap.hidden = !filterable || !(auto || f.filterForced);
  if (f.filterWrap.hidden && f.filter.value) { f.filter.value = ""; f.ctx.query = ""; }
  const focused = f.body.contains(document.activeElement) ? document.activeElement : null;
  const scroll = f.body.scrollTop;
  f.body.replaceChildren();
  const draw = views.get(t);
  try {
    if (draw) draw(f.body, p.view, f.ctx);
    else f.body.append(kb("ui:code", { code: JSON.stringify(p.view, null, 2), language: "json" }));
  } catch (e) { f.body.replaceChildren(callout("danger", `view ${t}: ${e.message}`)); }
  // While filtering, how many rows of the whole the filter keeps (tables and lists).
  if (f.ctx.query && !f.filterWrap.hidden && !p.view.explore) { // explore counts its own
    const shown = f.body.querySelectorAll("tbody tr, .q-card, .kb-list__item, .card, .cal-chip").length;
    f.filterCount.hidden = false;
    f.filterCount.textContent = T.filterRows(shown, countOf(p.view));
  } else f.filterCount.hidden = true;
  if (f.ctx.drafts) {
    for (const [key, node] of f.ctx.drafts) if (!f.body.contains(node)) f.ctx.drafts.delete(key);
    if (focused && f.body.contains(focused)) focused.focus({ preventScroll: true });
  }
  // What is drawn anew keeps the keyboard's place by its name.
  if (focused?.dataset.part) [...f.body.querySelectorAll("[data-part]")].find((x) => x.dataset.part === focused.dataset.part)?.focus({ preventScroll: true });
  f.body.scrollTop = scroll;
  if ((p.actions || []).some((a) => a.kind === "program" && typeof a.name === "string" && a.name.startsWith("say:"))) {
    requestMod().then((m) => m.attachInlineComposer(E, f)).catch(() => {});
  } else {
    f.el.querySelector(".inline-composer")?.remove();
  }
}
const countOf = (v) => v.lanes ? v.lanes.reduce((n, l) => n + (l.items || []).length, 0) : (v.rows || v.items || v.events || v.entries || []).length;
function rerenderAll() { for (const f of S.frames) renderFrame(f); }
function refreshAll() { refreshId(true); for (const f of S.frames) loadPanel(f); loadPulse(); }

// ---------------------------------------------------------------- live
// The server says when cpt's record changed, and in which compartments (GET /api/events,
// server-sent events read through fetch so the key goes in a header). The panels then read
// again at once, as on a refresh: the stream carries no content. Bursts are folded into one
// read; a panel still reading is read once more after it.
function reloadLive(v) {
  if (S.paused || document.hidden) {
    S.missed = true;
    // The panels wait until they are seen; the gadget may be in sight.
    if (!S.paused && gadget() && !S.liveTimer) S.liveTimer = setTimeout(() => { S.liveTimer = null; refreshId(true); loadPulse(); }, 300);
    return;
  }
  if (S.compartment && !v.all && v.compartments.length && !v.compartments.includes(S.compartment)) return;
  // While agents work the log grows all the time: read at most every LIVE_EVERY ms, and do
  // read (a wait begun is not put off by what comes meanwhile).
  if (S.liveTimer) return;
  S.liveTimer = setTimeout(() => {
    S.liveTimer = null; S.liveAt = performance.now();
    refreshId(true);
    for (const f of S.frames) {
      if (f.reading) { f.again = true; continue; }
      f.reading = true;
      loadPanel(f).finally(() => { f.reading = false; if (f.again) { f.again = false; reloadLive({ all: true, compartments: [] }); } });
    }
    loadPulse();
  }, Math.max(300, (S.liveAt ?? -LIVE_EVERY) + LIVE_EVERY - performance.now()));
}
const LIVE_EVERY = 3000;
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
          // The server counts changes for this page from `hello` on: what changed between
          // the panels' last read and it (a first load, or while not connected) is in no
          // `changed`, so the panels are read once more.
          if (kind === "hello") { S.live = !!v.following; wait = 1000; setStatus(); reloadLive({ all: true, compartments: [] }); }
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
  if (scroll && S.frames[i]) { S.frames[i].el.scrollIntoView({ block: "nearest", behavior: "smooth" }); S.frames[i].el.querySelector("tbody tr, .q-card, .card, .kb-list__title, button.tile")?.focus(); }
}

// Up and down move between the rows or cards of a panel (the inbox is worked from the keys:
// j/k between panels, arrows within one, a for the first action, Enter to open).
document.addEventListener("keydown", (e) => {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
  const at = document.activeElement;
  if (!at || !at.matches("tbody tr.clickable, .q-card, .card")) return;
  const panel = at.closest(".panel");
  const all = [...panel.querySelectorAll("tbody tr.clickable, .q-card, .card")];
  const next = all[all.indexOf(at) + (e.key === "ArrowDown" ? 1 : -1)];
  if (next) { e.preventDefault(); next.focus(); next.scrollIntoView({ block: "nearest" }); }
});

// Fuzzy matching, as the pickers of VS Code, Raycast or Linear do it: every token of the
// query must be a subsequence of the text; hits at a word's start and consecutive hits
// score higher, an exact substring higher still. `positions` marks the matched letters.
function fuzzOne(q, t) {
  let start = 0, score = 0, prev = -2; const positions = [];
  for (let i = 0; i < q.length; i++) {
    const idx = t.indexOf(q[i], start);
    if (idx < 0) return null;
    positions.push(idx);
    const wordStart = idx === 0 || /[\s\-_\/:：・（(\[]/.test(t[idx - 1]);
    score += 1 + (idx === prev + 1 ? 3 : 0) + (wordStart ? 5 : 0);
    prev = idx; start = idx + 1;
  }
  const sub = t.indexOf(q);
  if (sub >= 0) score += 12 + (sub === 0 ? 6 : 0) - Math.min(sub, 20) * 0.2;
  return { score, positions };
}
function fuzz(query, text) {
  const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!tokens.length) return { score: 0, positions: [] };
  const hay = text.toLowerCase();
  let score = 0; const positions = [];
  for (const tk of tokens) {
    const m = fuzzOne(tk, hay);
    if (!m) return null;
    score += m.score; positions.push(...m.positions);
  }
  return { score: score - hay.length * 0.05, positions: [...new Set(positions)].sort((a, b) => a - b) };
}
// The label with its matched letters in <mark> (positions are indexes into the lowercase
// text; letters beyond the label's own length belong to the keywords and are not drawn).
function marked(label, positions) {
  const set = new Set((positions || []).filter((i) => i < label.length));
  if (!set.size) return document.createTextNode(label);
  const frag = document.createDocumentFragment();
  let cur = "", inMark = false;
  const flush = () => { if (!cur) return; frag.append(inMark ? h("mark", { text: cur }) : document.createTextNode(cur)); cur = ""; };
  for (let i = 0; i < label.length; i++) {
    const hit = set.has(i);
    if (hit !== inMark) { flush(); inMark = hit; }
    cur += label[i];
  }
  flush();
  return frag;
}

// The palette's target: the label first (a hit there outranks any keyword hit), then the
// label with its keywords. The length penalty counts the label only, or long keyword
// strings (a table row's cells) would sink under short commands for the same match.
function fuzzTarget(query, label, keywords) {
  const lm = fuzz(query, label);
  if (lm) return { score: lm.score + 8, positions: lm.positions };
  if (!keywords) return null;
  const full = `${label} ${keywords}`;
  const km = fuzz(query, full);
  if (!km) return null;
  return { score: km.score + (full.length - label.length) * 0.05, positions: km.positions };
}

// The settings sections' search words live in settings.js (one list for the nav and the
// palette); the module is read once, the first time the palette opens.
let SETTINGS_KEYWORDS = null;
async function loadSettingsKeywords() {
  if (SETTINGS_KEYWORDS) return;
  try { const m = await import("/settings.js"); SETTINGS_KEYWORDS = m.SETTINGS_SEARCH || {}; } catch { SETTINGS_KEYWORDS = {}; }
}
const settingsKeywords = (id) => SETTINGS_KEYWORDS ? ((SETTINGS_KEYWORDS[S.desc?.config.locale === "en" ? "en" : "ja"] || {})[id] || "") : "";

// ---------------------------------------------------------------- commands & keys
// What the palette offers, grouped: layouts, compartments, the panels of the layout on
// show (jump straight to one), the settings' sections, the kits, and the actions.
function commands() {
  const list = [];
  const push = (section, x) => list.push({ section, ...x });
  for (const n of layoutNames()) push("layout", { label: `${T.switchTo}: ${S.desc.config.layout[n].title || n}`, run: () => showLayout(n), cmd: `layout ${n}`, keywords: n });
  push("compartment", { label: `${T.compartmentFilter}: ${T.all}`, run: () => { S.compartment = null; drawChrome(); loadLayout(); }, cmd: "compartment" });
  for (const c of S.desc.compartments) push("compartment", { label: `${T.compartmentFilter}: ${c}`, run: () => { S.compartment = c; drawChrome(); loadLayout(); }, cmd: `compartment ${c}`, keywords: c });
  for (const f of S.frames) {
    const title = f.data?.title || f.spec.title || (S.desc.panels.find((p) => p.name === f.spec.use)?.title ?? f.spec.use);
    push("panel", { label: `${T.panelJump}: ${title}`, run: () => setFocus(f.index), keywords: `${f.spec.use} panel` });
  }
  push("settings", { label: T.settings, run: () => openSettings(), cmd: "settings" });
  for (const t of SETTING_TABS) push("settings", { label: `${T.settings}: ${T[`set_${t}`] || t}`, run: () => openSettings(t), keywords: settingsKeywords(t) });
  push("kit", { label: T.kits, run: () => openKits(), cmd: "kits", keywords: "kit" });
  push("action", { label: T.triageCmd, run: openTriage, cmd: "triage", keywords: "queue review accept triage" });
  push("action", { label: T.requestCmd, run: openRequest, cmd: "request", keywords: "ask desk kit agenda decision request" });
  push("action", { label: T.gadget, run: openGadget, cmd: "gadget", keywords: "gadget pip window 小窓 ガジェット" });
  push("action", { label: T.refresh, run: refreshAll, cmd: "refresh" });
  push("action", { label: S.paused ? T.resume : T.pause, run: togglePause, cmd: "pause" });
  push("action", { label: T.theme, run: cycleTheme, cmd: "theme" });
  push("action", { label: T.help, run: showHelp, cmd: "help" });
  const keyOf = Object.fromEntries(Object.entries(S.desc.config.keys).map(([k, v]) => [v, k]));
  for (const x of list) x.key = x.cmd ? keyOf[x.cmd] : undefined;
  return list;
}
const SECTION_NAME = () => ({ layout: T.secLayout, compartment: T.secCompartment, panel: T.secPanel, settings: T.secSettings, kit: T.secKit, action: T.secAction, row: T.secRow });
// What is on the screen right now, as search results: a table's rows and a list's items,
// opening their detail straight from the palette. They only join a typed search (the empty
// palette stays a list of commands); a row in two panels is offered once.
function contentItems() {
  const out = [], seen = new Set();
  for (const f of S.frames) {
    const v = f.data?.view;
    if (!v) continue;
    const panelTitle = f.data?.title || f.spec.title || (S.desc.panels.find((p) => p.name === f.spec.use)?.title ?? f.spec.use);
    if (v.type === "table" && v.columns?.length) {
      const firstKey = v.columns[0].key;
      for (const r of (v.rows || []).slice(0, 60)) {
        const title = plain(r.cells?.[firstKey]);
        if (!title || seen.has(`t:${title}`)) continue;
        seen.add(`t:${title}`);
        out.push({ section: "row", searchOnly: true, label: title, hint: panelTitle, keywords: Object.values(r.cells || {}).map(plain).join(" "),
          run: () => { setFocus(f.index, false); openDetail(r, v.columns, f.ctx); } });
      }
    } else if (v.type === "list") {
      for (const i of (v.items || []).slice(0, 60)) {
        if (!i.title || seen.has(`l:${i.title}`)) continue;
        seen.add(`l:${i.title}`);
        out.push({ section: "row", searchOnly: true, label: i.title, hint: panelTitle, keywords: `${i.subtitle || ""} ${(i.badges || []).join(" ")}`,
          run: () => { setFocus(f.index, false); openItem(i, f.ctx); } });
      }
    } else if (v.type === "timeline") {
      for (const e of (v.events || []).slice(0, 60)) {
        if (!e.title || seen.has(`e:${e.title}`)) continue;
        seen.add(`e:${e.title}`);
        out.push({ section: "row", searchOnly: true, label: e.title, hint: panelTitle, keywords: `${e.body || ""} ${e.time || ""}`,
          run: () => { setFocus(f.index, false); openEvent(e); } });
      }
    } else if (v.type === "board") {
      for (const l of v.lanes || []) {
        for (const i of (l.items || []).slice(0, 30)) {
          if (!i.title || seen.has(`b:${i.title}`)) continue;
          seen.add(`b:${i.title}`);
          out.push({ section: "row", searchOnly: true, label: i.title, hint: panelTitle, keywords: `${i.subtitle || ""} ${(i.badges || []).join(" ")} ${l.title || ""}`,
            run: () => { setFocus(f.index, false); openItem(i, f.ctx); } });
        }
      }
    }
  }
  return out;
}
function run(cmd) {
  const [c, arg] = cmd.split(/\s+/);
  switch (c) {
    case "layout": return showLayout(arg);
    case "refresh": return refreshAll();
    case "pause": return togglePause();
    case "search": { const f = S.frames[Math.max(0, S.focus)]; if (f && !f.filterBtn.hidden) { f.filterForced = true; renderFrame(f); f.filter.focus(); f.filter.select(); } return; }
    case "palette": return openPalette();
    case "help": return showHelp();
    case "settings": return openSettings(arg);
    case "kits": return openKits(arg);
    case "triage": return openTriage();
    case "request": return openRequest(arg);
    case "gadget": return openGadget();
    case "voice": return voice ? voice.start(new Event("keydown")) : toast(T.noVoice);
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
function togglePause() { S.paused = !S.paused; drawChrome(); gadget()?.show(); if (!S.paused) refreshAll(); }

function openPalette() {
  let all = commands(), extras = [];
  let sel = 0, shown = [];
  const input = h("input", { type: "text", class: "kb-input", placeholder: T.searchCmd, "aria-label": T.palette });
  const ul = h("ul", { role: "listbox", class: "palette-list" });
  const d = $("modal");
  d.classList.remove("wide");
  const pick = (i) => { const c = shown[i]; if (!c) return; d.close(); c.run(); };
  const markSel = () => ul.querySelectorAll('[role="option"]').forEach((li, i) => li.setAttribute("aria-selected", String(i === sel)));
  // One row: the label (matched letters marked when searching), the section it belongs
  // to while searching, the key it is bound to.
  const row = (c, i, positions) => h("li", { role: "option", "aria-selected": String(i === sel), onclick: () => pick(i),
    onmouseenter: () => { if (sel !== i) { sel = i; markSel(); } } },
    h("span", { class: "palette-label" }, marked(c.label, positions)),
    input.value.trim() && c.section ? h("span", { class: "palette-sec", text: c.hint || (SECTION_NAME()[c.section] || c.section) }) : null,
    c.key ? h("kbd", { text: c.key }) : null);
  const draw = () => {
    const q = input.value.trim();
    const rows = [];
    if (!q) {
      // Nothing typed: the commands, grouped under their section (the rows on the screen
      // join only a typed search, or the first thing seen would be noise).
      shown = all.filter((c) => !c.searchOnly);
      let last = null, idx = 0;
      for (const c of shown) {
        if (c.section !== last) { rows.push(h("li", { class: "palette-group", text: (SECTION_NAME()[c.section] || c.section) })); last = c.section; }
        rows.push(row(c, idx++));
      }
    } else {
      const universe = all.concat(contentItems());
      const scored = universe.map((c) => ({ c, m: fuzzTarget(q, c.label, c.keywords) })).filter((x) => x.m).sort((a, b) => b.m.score - a.m.score).slice(0, 30);
      shown = scored.map((x) => x.c);
      scored.forEach((x, i) => rows.push(row(x.c, i, x.m.positions)));
      if (!rows.length) rows.push(h("li", { class: "palette-group", text: T.noMatches }));
    }
    sel = Math.max(0, Math.min(sel, shown.length - 1));
    ul.replaceChildren(...rows);
    ul.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  };
  input.addEventListener("input", () => { sel = 0; draw(); });
  input.addEventListener("keydown", (e) => {
    const down = e.key === "ArrowDown" || (e.ctrlKey && e.key === "n"), up = e.key === "ArrowUp" || (e.ctrlKey && e.key === "p");
    if (down || up) { sel = (sel + (down ? 1 : -1) + shown.length) % Math.max(1, shown.length); draw(); e.preventDefault(); }
    else if (e.key === "Enter") { pick(sel); e.preventDefault(); }
  });
  // The kits and the settings sections' search words are read once the palette is open:
  // they join the list in place, the query and the selection are kept.
  const rebuild = () => { if (!d.open) return; const q = input.value, at = sel; all = commands().concat(extras); input.value = q; sel = at; draw(); };
  loadSettingsKeywords().then(rebuild);
  api("GET", "/api/kits").then((r) => {
    extras = (r.items || []).map((k) => ({ section: "kit", label: `${T.kits}: ${k.kit}`, keywords: "kit", run: () => openKits(k.kit) }));
    rebuild();
  }).catch(() => {});
  d.replaceChildren(h("div", { class: "palette" }, input, ul, h("div", { class: "palette-foot", text: T.paletteHint })));
  draw(); d.showModal(); input.focus();
}

const keysTable = (keys) => kb("ui:table", { columns: [{ key: "k", label: T.kbd, mono: true }, { key: "c", label: T.cmd }], rows: Object.entries(keys).map(([k, c]) => ({ k, c })) });
// The keys, grouped by what they do (moving, one panel, the console), each with the words
// the palette uses for the same command instead of the command's internal name.
const CMD_GROUP = { layout: "helpMove", compartment: "helpMove", "focus-next": "helpMove", "focus-prev": "helpMove", "drawer-close": "helpMove",
  search: "helpPanel", act: "helpPanel", refresh: "helpPanel",
  triage: "helpApp", request: "helpApp",
  palette: "helpApp", settings: "helpApp", kits: "helpApp", help: "helpApp", theme: "helpApp", pause: "helpApp", voice: "helpApp" };
function showHelp() {
  const items = commands();
  const FALLBACK = { act: () => T.cmdAct, search: () => T.cmdSearch, "focus-next": () => T.cmdFocusNext, "focus-prev": () => T.cmdFocusPrev, "drawer-close": () => T.cmdDrawerClose, compartment: () => T.cmdCompartment };
  const labelOf = (cmd) => items.find((x) => x.cmd === cmd)?.label || (FALLBACK[cmd.split(/\s+/)[0]] ? FALLBACK[cmd.split(/\s+/)[0]]() : cmd);
  const groups = { helpMove: [], helpPanel: [], helpApp: [] };
  for (const [k, c] of Object.entries(S.desc.config.keys)) (groups[CMD_GROUP[c.split(/\s+/)[0]] || "helpApp"] || groups.helpApp).push({ k, c: labelOf(c) });
  const body = h("div", { class: "help-groups" }, ["helpMove", "helpPanel", "helpApp"].filter((g) => groups[g].length)
    .map((g) => kb("ui:settings-group", { title: T[g] }, keysTable(Object.fromEntries(groups[g].map((x) => [x.k, x.c]))))));
  modal(T.help, body, [{ label: T.close, result: true }]);
}

function keyName(e) {
  let k = e.key === " " ? "space" : e.key.toLowerCase();
  if (e.key === "?") k = "?";
  const mods = [e.ctrlKey && "ctrl", e.metaKey && "meta", e.altKey && "alt"].filter(Boolean);
  return [...mods, k].join("+");
}
let seq = [], seqTimer = null, holdKey = null;
document.addEventListener("keyup", (e) => { if (holdKey && e.key === holdKey) { holdKey = null; if (voice) voice.stop(); } });
document.addEventListener("keydown", (e) => {
  if ($("modal").open) return;
  if (e.target.closest("input, textarea, select, [contenteditable]")) { if (e.key === "Escape") e.target.blur(); return; }
  let k = keyName(e);
  if (k === "meta+k") k = "ctrl+k";
  seq.push(k); clearTimeout(seqTimer); seqTimer = setTimeout(() => { seq = []; }, 1000);
  const keys = S.desc?.config.keys || {};
  const typed = seq.join(" ");
  if (keys[typed]) { e.preventDefault(); seq = []; if (keys[typed] === "voice") holdKey = e.key; run(keys[typed]); return; }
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
async function reload() { kept.clear(); const loc = S.desc?.config.locale; S.desc = await api("GET", "/api/console"); if (S.desc.config.locale !== loc) await loadMessages(); applyLook(); if (!S.desc.config.layout[S.layout]) S.layout = S.desc.config.start; drawChrome(); loadLayout(); }

// The settings, the kits and push-to-talk are modules of their own (settings.js, kits.js,
// voice.js), loaded when first used; they get the page's helpers here, nothing global.
const E = {
  get S() { return S; }, get T() { return T; }, key: () => KEY,
  $, h, kb, field, pickField, writtenField, btn, memoReply, opts, callout, toast, modal, modalStack, api, doAction, reload, refreshAll, loadPulse, setValue, saveSetting, fuzz,
  emptyEl, badgeEl, keysTable, openReview, openSettings, settled, openRequest: (t, given) => openRequest(t, given), planTask: async (ask) => (await requestMod()).planTask(E, ask), layoutEditor: () => layoutEditor(), operatorEditor: (f) => operatorEditor(f),
  kitPane: (o) => kitsMod.kitPane(E, o), openKits: (k) => openKits(k),
};
async function openTriage() {
  try {
    if ($("modal").open) $("modal").close();
    const m = await triageMod();
    await m.openTriage(E);
  } catch (e) { toast(e.message, "bad"); }
}
// The small window that stays in front (gadget.js). Asked for by a press or a key, as the
// browser wants it: so the module is loaded as the page starts, not then.
function openGadget() {
  if (!gadgetMod) return toast(T.working);
  gadgetMod.openGadget(E).catch((e) => toast(e.message, "bad"));
}
async function openRequest(tab, given) {
  try {
    if ($("modal").open) $("modal").close();
    const m = await requestMod();
    await m.openRequestModal(E, tab || "desk", given);
  } catch (e) { toast(e.message, "bad"); }
}
let kitsMod = null;
const group = (title, description, ...rows) => kb("ui:settings-group", { title, description: description || undefined }, ...rows);
const SETTING_TABS = ["home", "ai", "compartments", "devices", "look", "layouts", "keys", "operator", "file", "ext"];
async function openSettings(tab = "home", arg) {
  try {
    kitsMod = kitsMod || await import("/kits.js");
    const m = await import("/settings.js");
    // From one settings page to another: what was typed and not saved stays.
    const inside = $("modal").open && !!$("modal").querySelector(".settings");
    if ($("modal").open) $("modal").close();
    // A Go action carries its whole filter ({file, panel, ...}); a caller that passes a
    // string still means the operator's file.
    const filter = arg && typeof arg === "object" ? arg : arg ? { file: arg } : undefined;
    m.openSettingsPage(E, tab === "llms" ? "ai" : tab === "compartments2" ? "compartments" : tab, filter, inside);
  } catch (e) { toast(e.message, "bad"); }
}
async function openKits(kit) {
  try { kitsMod = kitsMod || await import("/kits.js"); if ($("modal").open) $("modal").close(); kitsMod.openKitsPage(E, kit); } catch (e) { toast(e.message, "bad"); }
}
// Push-to-talk, when its program is registered: a button that records while held.
let voice = null;
async function drawVoice() {
  const there = document.querySelector(".tools .mic");
  if (!S.desc.voice) { if (there) there.remove(); voice = null; return; }
  if (there) return;
  try { const m = await import("/voice.js"); voice = m.voiceButton(E); $("btn-palette").before(voice.el); } catch (e) { toast(e.message, "bad"); }
}

// What became of a save: said in one place, for every page that saves the operator's files.
// Something of it may wait: why, and the accept at once, showing what waits. True: all saved.
async function settled(r, on = T.savedOn) {
  const written = [...(r.written || []), ...(r.labels || [])];
  if (!r.saved) toast([`${T.notSaved}: ${(r.problems || []).join(" / ")}`, written.length ? T.partly(written.join(", ")) : ""].filter(Boolean).join("\n"), "bad");
  else if (!r.accept) toast(on);
  if (r.accept) {
    const why = T.waitsWhy[r.waits];
    if (r.saved) toast(T.needAccept);
    await doAction({ kind: "person", label: T.accept, argv: ["ext", "accept"], fields: [], note: why && (r.waits_detail ? `${why}: ${r.waits_detail}` : why) });
  }
  return r.saved === true;
}
// Saving one of cpt's settings: what cpt said, then the accept if any of it waits.
async function saveSetting(method, path, body, after) {
  try {
    const r = await api(method, path, body);
    if (!(await settled(r, r.in_effect ? T.savedOn : T.labelSaved))) { if (r.written) await reload(); return false; }
    // These writes change cpt's governed state. Read the console description again so the
    // first-run checklist, compartments and chrome problems do not keep the pre-write answer.
    await reload();
    if (after) await after();
    return true;
  } catch (e) { toast(e.message, "bad"); return false; }
}
const viewOnlyNote = () => callout("info", T.viewOnly, T.viewOnlyHint);
const loading = () => kb("ui:skeleton", { lines: 4, shape: "card" });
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
    wrap.replaceChildren(...[
      // What waits is said once, at the top of the settings.
      st.accepted === false ? null : callout("success", T.allAccepted),
      r.person ? h("span", {}) : viewOnlyNote(),
      sel.el, path, ta.el, msg,
      h("div", { class: "row end" }, kb("ui:text", { text: T.opSave, variant: "caption" }),
        btn(T.save, "primary", async () => {
          if (!current) return;
          try { const x = await api("PUT", "/api/operator/file", { file: current, text: ta.input.value, if_sha256: sha }); if (x.saved) { await settled(x); await reload(); again(); } else msg.replaceChildren(callout("danger", T.notSaved, x.problems.join("\n"))); }
          catch (e) { msg.replaceChildren(callout("danger", e.message)); }
        }, { disabled: !r.person }))].filter(Boolean));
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
    const behind = S.desc.layouts_behind || [];
    const standard = behind.length ? callout("info", T.standardHint, T.standardTitle) : null;
    if (standard) standard.append(h("div", { class: "row" }, btn(T.standardAdd, "primary", async () => {
      try { const r = await api("POST", "/api/layouts/standard", {}); if (!r.saved) return toast(`${T.notSaved}: ${r.problems.join("; ")}`, "bad"); toast(T.saved); $("modal").close(); await reload(); } catch (e) { toast(e.message, "bad"); }
    }, { small: true })));
    wrap.replaceChildren(...[standard].filter(Boolean),
      group(T.layout, null, pick.el,
        h("div", { class: "row fields" },
          field("ui:text-field", { label: T.title, value: draft.title || "" }, (v) => { draft.title = v; }).el,
          field("ui:text-field", { label: T.about, value: draft.about || "" }, (v) => { draft.about = v || undefined; }).el,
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
  if ($("btn-notify")) $("btn-notify").onclick = toggleNotify;
  if ($("btn-triage")) $("btn-triage").onclick = openTriage;
  if ($("btn-holds")) $("btn-holds").onclick = () => {
    showPanel("holds");
  };
  if ($("btn-running")) $("btn-running").onclick = () => {
    showPanel("activity", "sessions");
  };
  if ($("btn-request")) $("btn-request").onclick = () => openRequest("do");
  $("btn-palette").onclick = openPalette;
  $("btn-gadget").onclick = openGadget;
  $("btn-theme").onclick = cycleTheme;
  $("btn-settings").onclick = () => openSettings();
  $("drawer-close").onclick = closeDrawer;
  $("scrim").onclick = closeDrawer;
  document.addEventListener("visibilitychange", () => { if (!document.hidden && !S.paused && S.frames.length) { S.missed = false; refreshAll(); } });
  if (!KEY) return showKeyHelp(false);
  try { S.desc = await api("GET", "/api/console"); } catch (e) {
    if (isKeyError(e)) return showKeyHelp(true);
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
  import("/gadget.js").then((m) => { gadgetMod = m; }).catch((e) => toast(e.message, "bad"));
  live();
}
start();
