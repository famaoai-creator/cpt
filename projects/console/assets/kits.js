import { itemList } from "/accept.js";

// cpt console: the kits. One page per installed kit: what it is for, its steps to ready
// (each with the act that does it, never one click for all), how to start it (give its
// drop intake a file), and what its work made (open one to review it). Everything here is
// cpt's answer read again (GET /api/kits): the page keeps no state of its own.

const W = {
  ja: {
    kits: "キット", noKits: "入っているキットはありません", noKitsHint: "端末で cpt kit install <フォルダ> で入れます。", compartment: "コンパートメント", choose: "コンパートメントを選んでください（どこに足すかを決めるため）",
    steps: "準備", left: (n) => `あと ${n} つ`, ready: "準備OK", optional: "任意", adopt: "内容を見て足す", accept: "承認する", copy: "コマンドを写す",
    adoptTitle: "キットの依頼を足す", adoptHint: "いまの設定に足りないものだけを足します。あなたが決めた値は上書きしません。",
    willAdd: "足すもの", full: "依頼の全文", widen: "この変更は権限を広げます", widenSave: "広げて足す", added: "足しました",
    waitAccept: "承認を待っています：上の「承認する」か、端末で cpt ext accept", proposed: "キューに提案しました：cpt queue（またはキューの画面）で apply と答えてください", conflict: "いまの設定と食い違うため、足していません", what: "何を許すことになるか", yours: "次の項目は、あなたが決めた値が使われています。キットの案では上書きしません。", item: "項目", yourValue: "あなたの値（使用中）", kitValue: "キットの案", start: "始める", startHint: "ファイルを渡すと、取り込みが次に回ったとき（cpt intake poll）に作業が始まります。",
    opens: (r) => `開くレシピ：${r}`, file: "ファイル", name: "ファイル名", pickFile: "ファイルを選ぶ", dropHint: "ここにファイルをドラッグ＆ドロップ、またはクリックして選択", give: "渡す", given: "渡しました", tooBig: "512 KiB までのテキストです",
    works: "このキットの作業", noWorks: "まだ作業はありません", review: "開く", notReady: "準備が終わると、ここから始められます", back: "← キット一覧", cancel: "やめる",
    by: (s) => ({ delivered: "納品待ち", accepted: "受け入れ済み", open: "作業中", held: "保留", rejected: "差し戻し" }[s] || s),
  },
  en: {
    kits: "Kits", noKits: "No kit is installed", noKitsHint: "Install one at a terminal: cpt kit install <folder>.", compartment: "Compartment", choose: "Choose a compartment (where it is added)",
    steps: "Getting ready", left: (n) => `${n} to go`, ready: "Ready", optional: "optional", adopt: "Look and add", accept: "Accept", copy: "Copy the command",
    adoptTitle: "Add what the kit requests", adoptHint: "Only what is missing is added; a value you set is never overwritten.",
    willAdd: "What is added", full: "The request in full", widen: "This change widens what is allowed", widenSave: "Widen and add", added: "Added",
    waitAccept: "Waiting for your accept: Accept above, or cpt ext accept at a terminal", proposed: "Proposed into your queue: answer apply in cpt queue (or the queue page)", conflict: "Nothing was added: your settings say differently", what: "What it allows", yours: "For these, the value you set is in use. The kit's does not overwrite it.", item: "Item", yourValue: "Yours (in use)", kitValue: "The kit's", start: "Start", startHint: "Give it a file: the work starts the next time the intake is polled (cpt intake poll).",
    opens: (r) => `Opens: ${r}`, file: "File", name: "File name", pickFile: "Choose a file", dropHint: "Drag & drop a text file here, or click to browse", give: "Give it", given: "Given", tooBig: "A text of at most 512 KiB",
    works: "Its works", noWorks: "No work yet", review: "Open", notReady: "Once ready, start it here", back: "← All kits", cancel: "Cancel",
    by: (s) => ({ delivered: "to review", accepted: "accepted", open: "in progress", held: "held", rejected: "sent back" }[s] || s),
  },
};
let L = W.ja;
const lang = (E) => (L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"]);

const load = (E, comp) => E.api("GET", `/api/kits${comp ? `?compartment=${encodeURIComponent(comp)}` : ""}`);

// The kits as a page of its own (g k): the list, and one kit's page beside it.
export function openKitsPage(E, want) {
  lang(E);
  let comp = E.S.compartment || null;
  let kit = want || null;
  const body = E.h("div", { class: "kits" });
  const draw = async () => {
    body.replaceChildren(E.kb("ui:skeleton", { lines: 4, shape: "card" }));
    let r;
    try { r = await load(E, comp); } catch (e) { return body.replaceChildren(E.callout("danger", e.message)); }
    const items = r.items || [];
    if (!items.length) return body.replaceChildren(E.kb("ui:empty-state", { title: L.noKits, description: L.noKitsHint }));
    kit = kit && items.some((k) => k.kit === kit) ? kit : items[0].kit;
    const picker = compartmentPicker(E, r, (v) => { comp = v; draw(); });
    const nav = E.h("nav", { class: "settings-nav" }, picker.el, items.map((k) => E.h("button", { type: "button", "aria-current": k.kit === kit ? "page" : undefined, onclick: () => { kit = k.kit; draw(); } },
      String(k.kit), E.h("span", { class: "chip", "data-tone": k.ready ? "ok" : "warn", text: k.ready ? "✓" : String(k.left) }))));
    body.replaceChildren(E.h("div", { class: "settings" }, nav, E.h("div", { class: "settings-pane" }, page(E, items.find((k) => k.kit === kit), r, draw))));
  };
  draw();
  E.modal(L.kits, body, [{ label: E.T.close, result: true }], true);
}

// Which compartment the kit is added to and used in (cpt's answer says which it read).
const compartmentPicker = (E, r, chosen) => E.field("ui:select", { label: L.compartment, value: r.compartment || "", options: [{ value: "", label: "—" }, ...(r.compartments || []).map((c) => ({ value: c, label: c }))] }, (v) => chosen(v || null));

// One kit's page, for the settings' pane (it reads cpt itself).
export function kitPane(E, { kit, compartment }) {
  lang(E);
  const wrap = E.h("div", {}, E.kb("ui:skeleton", { lines: 4, shape: "card" }));
  const draw = () => load(E, compartment).then((r) => {
    const k = (r.items || []).find((x) => x.kit === kit);
    wrap.replaceChildren(...(k ? [compartmentPicker(E, r, (v) => { compartment = v; draw(); }).el, page(E, k, r, draw)] : [E.kb("ui:empty-state", { title: L.noKits })]));
  }).catch((e) => wrap.replaceChildren(E.callout("danger", e.message)));
  draw();
  return wrap;
}

function page(E, k, r, again) {
  const person = !!r.person;
  const head = E.h("div", { class: "kit-head" },
    E.h("h3", { text: `${k.kit}` }), E.kb("ui:badge", { label: k.ready ? L.ready : L.left(k.left), tone: k.ready ? "success" : "warning" }),
    E.kb("ui:text", { text: String(k.description || ""), variant: "muted" }));
  // The steps, as a checklist: each undone one has its own act.
  const steps = E.h("ol", { class: "steps" }, k.steps.map((s) => {
    const act = !s.done && s.fix ? fixButton(E, k, s, person, again) : null;
    return E.h("li", { "data-done": s.done ? "1" : "0", "data-required": s.required ? "1" : "0" },
      E.h("span", { class: "step-mark", "aria-hidden": "true", text: s.done ? "✓" : s.required ? "○" : "◇" }),
      E.h("div", { class: "step-body" },
        E.h("strong", { text: s.title }), s.required ? null : E.h("span", { class: "muted", text: ` (${L.optional})` }),
        s.detail ? E.h("div", { class: "muted", text: String(s.detail) }) : null,
        s.summary && s.summary.length ? E.h("details", { class: "step-summary" }, E.h("summary", { text: L.what }), itemList(E, s.summary)) : null,
        s.differs?.length ? differs(E, s) : null,
        s.choose ? E.h("div", { class: "muted", text: L.choose }) : null),
      act);
  }));
  // How to start it: one drop box per drop intake, when ready.
  const starts = k.entrances.length && k.compartment
    ? (k.ready ? k.entrances.map((e) => dropBox(E, k, e, person, again)) : [E.kb("ui:text", { text: L.notReady, variant: "muted" })])
    : [];
  const works = (k.works || []);
  const workList = works.length ? E.h("ul", { class: "checks-list" }, works.map((w) => E.h("li", { "data-tone": w.stands === "delivered" ? "warning" : w.stands === "accepted" ? "ok" : "info" },
    E.h("strong", { text: String(w.goal || w.work) }), E.h("span", { class: "muted", text: `${L.by(w.stands || w.status)} · ${w.recipe || ""}` }),
    E.btn(L.review, "secondary", () => { E.$("modal").close(); E.openReview(w.compartment || k.compartment, w.work || w.id); }, { small: true }))))
    : E.kb("ui:text", { text: L.noWorks, variant: "muted" });
  return E.h("div", { class: "kit-page" }, head,
    E.kb("ui:settings-group", { title: L.steps }, steps),
    starts.length ? E.kb("ui:settings-group", { title: L.start, description: L.startHint }, ...starts) : null,
    k.compartment ? E.kb("ui:settings-group", { title: L.works }, workList) : null);
}

function fixButton(E, k, s, person, again) {
  const f = s.fix;
  if (f.kind === "copy") return E.btn(L.copy, "ghost", () => E.doAction({ kind: "copy", label: L.copy, text: f.text }), { small: true });
  if (f.kind === "terminal") return person
    ? E.btn(L.accept, "primary", async () => { await E.doAction({ kind: "person", label: L.accept, argv: f.argv, fields: [], confirm: s.detail }); again(); }, { small: true })
    : E.btn(L.copy, "ghost", () => E.doAction({ kind: "copy", label: L.copy, text: `cpt ${f.argv.join(" ")}` }), { small: true });
  if (f.kind === "adopt") return E.btn(L.adopt, "primary", () => adopt(E, k, s, again), { small: true, disabled: !person });
  return null;
}

// What the person's file says otherwise than the kit: theirs is used and stays.
function differs(E, s) {
  return E.h("div", { class: "differs" }, E.h("p", { class: "muted", text: L.yours }),
    E.h("table", {}, E.h("thead", {}, E.h("tr", {}, [L.item, L.yourValue, L.kitValue].map((t) => E.h("th", { text: t })))),
      E.h("tbody", {}, s.differs.map((d) => E.h("tr", {}, E.h("td", { text: d.path }), E.h("td", {}, E.h("code", { text: d.existing || "—" })), E.h("td", {}, E.h("code", { text: d.requested })))))));
}

// Adopt: what is added, in words and in full; widening is asked again, in red.
async function adopt(E, k, s, again) {
  const body = [E.kb("ui:text", { text: L.adoptHint, variant: "muted" }),
    s.summary?.length ? E.kb("ui:settings-group", { title: L.willAdd }, itemList(E, s.summary)) : null,
    s.differs?.length ? differs(E, s) : null,
    E.kb("ui:disclosure", { summary: L.full }, E.kb("ui:code", { code: s.text || "", language: "toml", title: s.file || "" }))].filter(Boolean);
  const yes = await E.modalStack(L.adoptTitle, E.h("div", {}, ...body), () => true);
  if (!yes) return;
  const send = (widen) => E.api("POST", "/api/kits/adopt", { kit: k.kit, compartment: k.compartment, request: s.request, widen });
  try {
    let x = await send(false);
    if (!x.saved && x.widens) {
      const ok = await E.modalStack(L.widen, E.callout("danger", x.widens), () => true);
      if (!ok) return;
      x = await send(true);
    }
    if (x.proposed) { E.toast(L.proposed); again(); return; }
    if (!x.saved && x.conflicts) return void (await E.modalStack(L.conflict, differs(E, { differs: x.conflicts }), () => true));
    if (!x.saved && !x.already) return E.toast((x.problems || []).join(" / "), "bad");
    E.toast(x.accept ? L.waitAccept : L.added);
    again();
  } catch (e) { E.toast(e.message, "bad"); }
}

function dropBox(E, k, e, person, again) {
  const name = E.field("ui:text-field", { label: L.name, placeholder: "2026-12-10-weekly.txt", disabled: !person });
  let text = null;
  const label = E.h("div", { class: "drop-zone-label", text: L.dropHint });
  const load = async (f) => {
    if (!f) return;
    if (f.size > 512 * 1024) { E.toast(L.tooBig, "bad"); return; }
    text = await f.text();
    label.textContent = `${f.name} (${(f.size / 1024).toFixed(1)} KiB)`;
    if (!name.get()) { name.input.value = f.name; name.value = f.name; }
  };
  const pick = E.h("input", { type: "file", accept: ".txt,.md,.vtt,.srt,.json,.csv,.toml,text/*", class: "drop-zone-input", disabled: !person, "aria-label": L.pickFile, onchange: async (ev) => {
    const f = ev.target.files[0];
    if (f) await load(f);
  } });
  const zone = E.h("label", { class: "drop-zone" }, pick, label);
  if (person) {
    zone.addEventListener("dragover", (ev) => { ev.preventDefault(); zone.classList.add("over"); });
    zone.addEventListener("dragleave", () => zone.classList.remove("over"));
    zone.addEventListener("drop", async (ev) => {
      ev.preventDefault();
      zone.classList.remove("over");
      const f = ev.dataTransfer?.files?.[0];
      if (f) await load(f);
    });
  }
  return E.h("div", { class: "drop" },
    E.h("strong", { text: e.intake }), e.opens?.length ? E.h("span", { class: "muted", text: ` — ${L.opens(e.opens.join(", "))}` }) : null,
    zone,
    E.h("div", { class: "row fields" }, name.el, E.btn(L.give, "primary", async () => {
      if (text == null) return E.toast(L.pickFile, "bad");
      try {
        const x = await E.api("POST", "/api/kits/drop", { compartment: k.compartment, intake: e.intake, name: name.input?.value || name.get(), text });
        if (!x.saved) return E.toast((x.problems || []).join(" / "), "bad");
        E.toast(`${L.given}: ${x.next}`); again();
      } catch (err) { E.toast(err.message, "bad"); }
    }, { disabled: !person })));
}
