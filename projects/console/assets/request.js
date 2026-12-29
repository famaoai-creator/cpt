// cpt console: smooth request submission — unified Request Composer (n) & inline desk chat composer.

const W = {
  ja: {
    title: "新しい依頼・登録",
    tabDo: "やりたいこと",
    doWhat: "何をしますか？",
    doPlaceholder: "例：議事録を作って / 契約書を確認して / 進捗報告の下書き…",
    doFile: "使うファイル（なければそのままで構いません）。ここに置くか、クリックして選びます",
    doNext: "次へ",
    doGo: "この内容で始める",
    doNewComp: "新しい区画の名前（英数字）",
    doUse: "この区画で進める",
    doStarted: "始めました。下書きができると、判断待ちに出ます",
    doLater: "準備が要ります",
    doTooBig: "30 MiB までのファイルを選んでください",
    tabDesk: "窓口に依頼",
    tabKit: "キットに渡す",
    tabAgenda: "予定・期限",
    tabDecision: "課題を挙げる",
    compartment: "コンパートメント",
    message: "依頼内容・相談",
    placeholder: "やってほしいこと、確認したいこと… (⌘⏎ で送信)",
    inlinePlaceholder: "窓口に依頼・メッセージ… (⌘⏎ で送信)",
    send: "送信",
    sending: "送信中…",
    sent: "送信しました",
    chipsLabel: "よく使う書き出し",
    chips: [
      { label: "状況を確認", text: "現在の進捗と詰まっている点を確認して報告してください。\n" },
      { label: "調査を依頼", text: "次の件について調査し、要点をまとめてください：\n" },
      { label: "文書を作成", text: "次の内容でドラフトを作成してください：\n" },
      { label: "修正を依頼", text: "次の点を修正してください：\n" },
    ],
    noDeskIn: (c) => `窓口がまだないコンパートメント：${c}`, addDesk: "窓口を足す", noDeskTitle: "窓口（desk）パネルがまだ利用できません",
    noDeskHint: "設定 › 拡張 から desk / desk-chat を登録・承認すると、ここから直接チャットで依頼できるようになります。",
    openExt: "拡張設定を開く",
    kitEmpty: "ファイルを渡せる準備済みのキットはありません（設定 › キット で準備状態を確認できます）。",
    openKits: "キットを開く",
    kitSelect: "渡す先（キット / 取り込み元）",
    dropHint: "ここにファイルをドラッグ＆ドロップ、またはクリックして選択（512 KiB まで）",
    fileName: "保存ファイル名",
    give: "渡す",
    given: "渡しました",
    tooBig: "512 KiB までのテキストファイルを選んでください",
    pickFile: "ファイルを選んでください",
    agendaTitle: "件名",
    agendaAt: "日時（日付のみ可）",
    agendaTimeOpt: "時刻（任意）",
    agendaKind: "種類",
    agendaDue: "期限",
    agendaEvent: "予定",
    agendaReminder: "リマインダー",
    agendaNote: "メモ（任意）",
    agendaAdd: "予定を登録",
    caseLabel: "案件（例: req-1）",
    issueTitle: "課題",
    subjectLabel: "対象（任意）",
    raiseBtn: "課題を挙げる",
    viewOnlyTitle: "見るだけモードです",
    viewOnlyHint: "端末で cpt-console gui を起動すると、ここから予定や課題を登録できます。",
    noComp: "先にコンパートメントを作成してください（設定 › コンパートメント）。",
    required: "必須です",
  },
  en: {
    title: "New request",
    tabDo: "What to do",
    doWhat: "What do you want done?",
    doPlaceholder: "For example: write the minutes / review a contract / draft a progress report…",
    doFile: "The file to use, if there is one. Drop it here, or click to choose",
    doNext: "Next",
    doGo: "Start with this",
    doNewComp: "A name for a new compartment (letters and digits)",
    doUse: "Go on in this compartment",
    doStarted: "Started. The draft shows up among what waits for you",
    doLater: "needs setting up first",
    doTooBig: "Choose a file of up to 30 MiB",
    tabDesk: "Ask the desk",
    tabKit: "Drop to kit",
    tabAgenda: "Agenda / due",
    tabDecision: "Raise issue",
    compartment: "Compartment",
    message: "What you want done",
    placeholder: "Describe what you need or want checked… (⌘⏎ to send)",
    inlinePlaceholder: "Message the desk… (⌘⏎ to send)",
    send: "Send",
    sending: "Sending…",
    sent: "Sent",
    chipsLabel: "Quick starters",
    chips: [
      { label: "Status check", text: "Please check current progress and any blockers.\n" },
      { label: "Research", text: "Please investigate and summarize:\n" },
      { label: "Draft doc", text: "Please draft a document covering:\n" },
      { label: "Fix", text: "Please revise the following:\n" },
    ],
    noDeskIn: (c) => `No desk yet in: ${c}`, addDesk: "Add a desk", noDeskTitle: "Desk panel is not available yet",
    noDeskHint: "Register and accept desk / desk-chat in Settings › Extensions to send requests directly from here.",
    openExt: "Open extension settings",
    kitEmpty: "No ready kit with a drop intake was found for this compartment.",
    openKits: "Open kits",
    kitSelect: "Target (kit / intake)",
    dropHint: "Drag & drop a text file here, or click to browse (up to 512 KiB)",
    fileName: "File name",
    give: "Drop file",
    given: "Delivered",
    tooBig: "Choose a text file up to 512 KiB",
    pickFile: "Choose a file first",
    agendaTitle: "Title",
    agendaAt: "Date",
    agendaTimeOpt: "Time (optional)",
    agendaKind: "Kind",
    agendaDue: "Due",
    agendaEvent: "Event",
    agendaReminder: "Reminder",
    agendaNote: "Note (optional)",
    agendaAdd: "Add to agenda",
    caseLabel: "Case (e.g. req-1)",
    issueTitle: "Issue",
    subjectLabel: "Subject (optional)",
    raiseBtn: "Raise issue",
    viewOnlyTitle: "View-only mode",
    viewOnlyHint: "Start cpt-console gui at a terminal to add agenda items or raise issues from here.",
    noComp: "Create a compartment first in Settings › Compartments.",
    required: "Required",
  },
};

function deskLabelFromAction(name) {
  return name.startsWith("say:") ? name.slice(4) : name;
}

function sayActionsOf(panel) {
  return (panel?.actions || []).filter((a) => a.kind === "program" && typeof a.name === "string" && a.name.startsWith("say:") && (a.fields || []).length === 1);
}

export function attachInlineComposer(E, frame) {
  const sayActs = sayActionsOf(frame.data);
  const existing = frame.el.querySelector(".inline-composer");
  if (!sayActs.length) {
    if (existing) existing.remove();
    return;
  }

  // Hide duplicate header action buttons for `say:` since the inline composer handles them directly.
  frame.headActs.querySelectorAll("button").forEach((b) => {
    if (sayActs.some((a) => a.label === b.textContent)) b.hidden = true;
  });

  // Preserve an active inline composer across live refreshes so typed drafts are never lost.
  if (existing && existing._updateSay) {
    existing._updateSay(sayActs);
    return;
  }

  const loc = E.S.desc?.config.locale === "en" ? "en" : "ja";
  const L = W[loc];

  let curActs = sayActs;
  let selected = curActs.find((a) => deskLabelFromAction(a.name) === E.S.compartment) || curActs[0];
  const select = E.h("select", {
    class: "kb-input inline-composer-comp",
    "aria-label": L.compartment,
    hidden: curActs.length <= 1,
    onchange: (e) => { selected = curActs.find((a) => a.name === e.target.value) || curActs[0]; },
  });
  const syncSelect = (nextActs) => {
    curActs = nextActs;
    const prevName = selected?.name;
    selected = curActs.find((a) => a.name === prevName) || curActs.find((a) => deskLabelFromAction(a.name) === E.S.compartment) || curActs[0];
    const sig = curActs.map((a) => a.name).join("\n");
    if (select.dataset.sig !== sig) {
      select.dataset.sig = sig;
      select.replaceChildren(...curActs.map((a) => E.h("option", { value: a.name, selected: a.name === selected.name, text: deskLabelFromAction(a.name) })));
    }
    select.hidden = curActs.length <= 1;
  };
  syncSelect(sayActs);

  const ta = E.h("textarea", {
    class: "kb-input inline-composer-input",
    rows: 1,
    placeholder: L.inlinePlaceholder,
    "aria-label": L.message,
  });
  const sendBtn = E.btn(L.send, "primary", () => submit(), { small: true });

  const autoResize = () => {
    ta.style.height = "auto";
    ta.style.height = `${Math.min(ta.scrollHeight, 120)}px`;
  };
  ta.addEventListener("input", autoResize);

  let busy = false;
  async function submit() {
    if (busy) return;
    const text = ta.value.trim();
    if (!text) { ta.focus(); return; }
    const fieldName = selected.fields[0].name;
    busy = true;
    sendBtn.disabled = true;
    sendBtn.textContent = L.sending;
    try {
      const r = await E.api("POST", "/api/act", { action: selected, input: { [fieldName]: text } });
      ta.value = "";
      autoResize();
      E.toast(r.message || L.sent);
      if (r.panel && E.S.frames[frame.index] === frame) {
        frame.data = r.panel;
        frame.ctx.rerender();
      }
      E.refreshAll();
      if (E.loadPulse) E.loadPulse();
    } catch (e) {
      E.toast(e.message, "bad");
    } finally {
      busy = false;
      sendBtn.disabled = false;
      sendBtn.textContent = L.send;
    }
  }

  ta.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      submit();
    }
  });

  const bar = E.h("div", { class: "inline-composer" }, select, ta, sendBtn);
  bar._updateSay = syncSelect;
  frame.el.append(bar);
}

async function discoverSayActions(E) {
  const fromFrames = E.S.frames.flatMap((f) => sayActionsOf(f.data));
  if (fromFrames.length) return fromFrames;
  // Probe layouts that include ext:desk-chat or ext:desk
  const layouts = E.S.desc?.config?.layout || {};
  for (const [lname, l] of Object.entries(layouts)) {
    const idx = (l.panel || []).findIndex((p) => p.use === "ext:desk-chat" || p.use === "ext:desk");
    if (idx >= 0) {
      try {
        const comp = E.S.compartment ? `&compartment=${encodeURIComponent(E.S.compartment)}` : "";
        const res = await E.api("GET", `/api/panel?layout=${encodeURIComponent(lname)}&index=${idx}${comp}`);
        const found = sayActionsOf(res.panel);
        if (found.length) return found;
      } catch { /* try next */ }
    }
  }
  return [];
}

/// Ask cpt what doing `ask` takes (POST /api/do): the request, then the file's bytes.
export async function planTask(E, ask, file) {
  const head = new TextEncoder().encode(`${JSON.stringify({ ...ask, file: file?.name })}\n`);
  const r = await fetch("/api/do", { method: "POST", headers: { "X-Cpt-Console": E.key(), "Content-Type": "application/octet-stream" }, body: new Blob(file ? [head, file] : [head]) });
  const v = await r.json().catch(() => ({ error: `HTTP ${r.status}` }));
  if (!r.ok) throw new Error(v.error || `HTTP ${r.status}`);
  return v;
}

/// `given`: a task of cpt's list ({task, what}) whose plan is asked for at once.
export async function openRequestModal(E, initialTab = "desk", given = null) {
  const loc = E.S.desc?.config.locale === "en" ? "en" : "ja";
  const L = W[loc];
  const compartments = (E.S.desc?.compartments || []).filter((c) => c !== "common");
  let tab = initialTab;
  const wrap = E.h("div", { class: "req-wrap" });
  const pane = E.h("div", { class: "req-pane" });

  const tabs = [
    { id: "do", label: L.tabDo },
    { id: "desk", label: L.tabDesk },
    { id: "kit", label: L.tabKit },
    { id: "agenda", label: L.tabAgenda },
    { id: "decision", label: L.tabDecision },
  ];

  const drawNav = () => {
    const seg = E.h("div", { class: "req-tabs", role: "tablist" },
      tabs.map((t) => E.h("button", {
        type: "button",
        role: "tab",
        class: "req-tab",
        "aria-selected": String(t.id === tab),
        onclick: () => { tab = t.id; renderNav(); drawPane(); },
      }, t.label)));
    return seg;
  };

  const navHost = E.h("div", {});
  const renderNav = () => navHost.replaceChildren(drawNav());

  const drawPane = async () => {
    pane.replaceChildren(E.kb("ui:skeleton", { lines: 4, shape: "card" }));
    if (tab === "do") drawDo(pane);
    else if (tab === "desk") await drawDesk(pane);
    else if (tab === "kit") await drawKit(pane);
    else if (tab === "agenda") drawAgenda(pane);
    else drawDecision(pane);
  };

  // Say what you want done: cpt answers with a question or a plan (cpt do); one button starts it.
  function drawDo(el) {
    const ask = { locale: loc };
    let file = null;
    const send = (extra) => planTask(E, { ...ask, ...extra }, file);
    const what = E.field("ui:textarea", { label: L.doWhat, rows: 3, placeholder: L.doPlaceholder, value: given?.what });
    const label = E.h("div", { class: "drop-zone-label", text: L.doFile });
    const take = (f) => {
      if (!f) return;
      if (f.size > 30 * 1024 * 1024) { E.toast(L.doTooBig, "bad"); return; }
      file = f;
      label.textContent = `${f.name} (${(f.size / 1024).toFixed(1)} KiB)`;
    };
    const zone = E.h("label", { class: "drop-zone" }, E.h("input", { type: "file", class: "drop-zone-input", onchange: (ev) => take(ev.target.files?.[0]) }), label);
    zone.addEventListener("dragover", (e) => { e.preventDefault(); zone.classList.add("over"); });
    zone.addEventListener("dragleave", () => zone.classList.remove("over"));
    zone.addEventListener("drop", (e) => { e.preventDefault(); zone.classList.remove("over"); take(e.dataTransfer?.files?.[0]); });
    const out = E.h("div", { class: "fmsg", role: "status", "aria-live": "polite" });
    let busy = false;
    const step = async (extra) => {
      if (busy) return;
      busy = true;
      ask.what = String(what.input?.value ?? what.get() ?? "").trim();
      out.replaceChildren(E.kb("ui:skeleton", { lines: 3, shape: "card" }));
      try {
        Object.assign(ask, extra);
        draw(await send());
      } catch (e) { out.replaceChildren(E.callout("danger", e.message)); } finally { busy = false; }
    };
    const pickers = (list, key) => E.h("div", { class: "req-chips" }, list.map((x) => E.btn(x.label, "secondary", () => step({ [key]: x.value }), { small: true })));
    const naming = (value) => {
      const f = E.field("ui:text-field", { label: L.doNewComp, value });
      return [f.el, E.h("div", { class: "row end" }, E.btn(L.doUse, "primary", () => { const n = String(f.input?.value ?? f.get() ?? "").trim(); if (n) step({ compartment: n }); }, { small: true }))];
    };
    const draw = (v) => {
      const kids = [E.callout(v.stage === "ready" ? "info" : "warning", v.task?.title || L.doWhat, v.message)];
      if (v.stage === "choose") kids.push(pickers((v.tasks || []).map((t) => ({ value: t.task, label: t.starts_here ? t.title : `${t.title}（${L.doLater}）` })), "task"));
      if (v.stage === "llm") kids.push(pickers((v.llms || []).map((n) => ({ value: n, label: n })), "llm"));
      if (v.stage === "where") kids.push(pickers((v.compartments || []).map((n) => ({ value: n, label: n })), "compartment"), ...naming(""));
      if (v.stage === "conflict") kids.push(...naming(v.suggest || ""));
      if (v.readme) kids.push(E.h("code", { text: v.readme }));
      if (v.stage === "ready") {
        kids.push(E.h("ol", {}, (v.will || []).map((s) => E.h("li", { text: s.text }))));
        for (const n of v.notes || []) kids.push(E.callout("warning", n));
        const go = E.btn(L.doGo, "primary", async () => {
          if (busy) return;
          busy = true;
          go.disabled = true;
          try {
            const r = await send({ apply: v.plan_sha256 });
            if (r.saved === false) throw new Error((r.problems || []).join(" / "));
            E.toast(L.doStarted);
            E.$("modal").close();
            await E.reload();
            E.refreshAll();
          } catch (e) { out.append(E.callout("danger", e.message)); } finally { busy = false; go.disabled = false; }
        });
        if (E.S.desc?.person) kids.push(E.h("div", { class: "row end" }, go));
        else kids.push(E.callout("info", L.viewOnlyTitle, L.viewOnlyHint));
      }
      out.replaceChildren(...kids);
    };
    // Asked anew: what was chosen for the last question does not stay.
    const here = () => (E.S.compartment && E.S.compartment !== "common" ? E.S.compartment : undefined);
    const fresh = () => step({ task: undefined, compartment: here(), llm: undefined });
    what.input?.addEventListener("keydown", (e) => { if ((e.ctrlKey || e.metaKey) && e.key === "Enter") { e.preventDefault(); fresh(); } });
    el.replaceChildren(what.el, zone, E.h("div", { class: "row end" }, E.btn(L.doNext, "primary", fresh)), out);
    if (given?.task) { step({ task: given.task, compartment: here() }); given = null; }
    setTimeout(() => what.input?.focus(), 0);
  }

  async function drawDesk(el) {
    const acts = await discoverSayActions(E);
    if (!acts.length) {
      const c = E.callout("info", L.noDeskTitle, L.noDeskHint);
      c.append(E.h("div", { class: "row" }, E.btn(L.openExt, "primary", () => { E.$("modal").close(); E.openSettings("ext"); }, { small: true })));
      el.replaceChildren(c);
      return;
    }
    let chosen = acts.find((a) => deskLabelFromAction(a.name) === E.S.compartment) || acts[0];
    const compSel = E.field("ui:select", {
      label: L.compartment,
      value: chosen.name,
      options: acts.map((a) => ({ value: a.name, label: deskLabelFromAction(a.name) })),
    }, (v) => { chosen = acts.find((a) => a.name === v) || acts[0]; });
    const ta = E.field("ui:textarea", { label: L.message, rows: 5, required: true, placeholder: L.placeholder });
    const msg = E.h("div", { class: "fmsg", role: "alert" });
    const chips = E.h("div", { class: "req-chips" },
      L.chips.map((ch) => E.btn(ch.label, "ghost", () => {
        if (!ta.input) return;
        const cur = ta.input.value;
        ta.input.value = cur ? `${cur.trimEnd()}\n${ch.text}` : ch.text;
        ta.value = ta.input.value;
        ta.input.focus();
      }, { small: true })));
    const submit = async () => {
      const text = String(ta.input?.value || ta.get() || "").trim();
      if (!text) { msg.replaceChildren(E.callout("danger", L.required)); ta.input?.focus(); return; }
      const fname = chosen.fields[0].name;
      try {
        const r = await E.api("POST", "/api/act", { action: chosen, input: { [fname]: text } });
        E.toast(r.message || L.sent);
        E.$("modal").close();
        E.refreshAll();
        if (E.loadPulse) E.loadPulse();
      } catch (e) {
        msg.replaceChildren(E.callout("danger", e.message));
      }
    };
    ta.input?.addEventListener("keydown", (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key === "Enter") { e.preventDefault(); submit(); }
    });
    // The compartments without a desk: what to do to ask there too.
    const without = compartments.filter((c) => !acts.some((a) => deskLabelFromAction(a.name) === c));
    const more = without.length ? E.h("div", { class: "row req-more-desks" }, E.kb("ui:text", { text: L.noDeskIn(without.join(", ")), variant: "caption" }),
      E.btn(L.addDesk, "ghost", () => { E.$("modal").close(); E.openSettings("devices", { file: "ext/desk.toml" }); }, { small: true })) : null;
    el.replaceChildren(
      ...[compSel.el, more].filter(Boolean),
      E.h("div", { class: "req-chips-wrap" }, E.kb("ui:text", { text: L.chipsLabel, variant: "caption" }), chips),
      ta.el,
      msg,
      E.h("div", { class: "row end" }, E.btn(L.send, "primary", submit)));
    setTimeout(() => ta.input?.focus(), 0);
  }

  async function drawKit(el) {
    if (!E.S.desc?.person) {
      el.replaceChildren(E.callout("info", L.viewOnlyTitle, L.viewOnlyHint));
      return;
    }
    const allComps = E.S.desc?.compartments || [];
    let comp = E.S.compartment || compartments[0] || allComps[0] || "";
    const renderForComp = async () => {
      el.replaceChildren(E.kb("ui:skeleton", { lines: 3, shape: "card" }));
      let r;
      try {
        r = await E.api("GET", `/api/kits${comp ? `?compartment=${encodeURIComponent(comp)}` : ""}`);
      } catch (e) {
        el.replaceChildren(E.callout("danger", e.message));
        return;
      }
      const drops = [];
      for (const k of r.items || []) {
        if (!k.ready || !k.compartment) continue;
        for (const ent of k.entrances || []) {
          drops.push({ kit: k.kit, compartment: k.compartment, intake: ent.intake, opens: ent.opens || [] });
        }
      }
      const compPick = E.field("ui:select", {
        label: L.compartment,
        value: comp,
        options: (r.compartments || allComps).map((c) => ({ value: c, label: c })),
      }, (v) => { comp = v; renderForComp(); });
      if (!drops.length) {
        const c = E.callout("info", L.kitEmpty);
        c.append(E.h("div", { class: "row" }, E.btn(L.openKits, "secondary", () => { E.$("modal").close(); E.openKits(); }, { small: true })));
        el.replaceChildren(compPick.el, c);
        return;
      }
      let sel = drops[0];
      const dropPick = E.field("ui:select", {
        label: L.kitSelect,
        value: `${sel.kit}:${sel.intake}`,
        options: drops.map((d) => ({ value: `${d.kit}:${d.intake}`, label: `${d.kit} / ${d.intake}${d.opens.length ? ` → ${d.opens.join(", ")}` : ""}` })),
      }, (v) => { sel = drops.find((d) => `${d.kit}:${d.intake}` === v) || drops[0]; });
      const nameField = E.field("ui:text-field", { label: L.fileName, placeholder: "input.txt", required: true });
      let fileText = null;
      const fileLabel = E.h("div", { class: "drop-zone-label", text: L.dropHint });
      const fileInput = E.h("input", {
        type: "file",
        accept: ".txt,.md,.vtt,.srt,.json,.csv,.toml,text/*",
        class: "drop-zone-input",
        onchange: async (ev) => {
          const f = ev.target.files?.[0];
          if (f) await loadFile(f);
        },
      });
      const loadFile = async (f) => {
        if (f.size > 512 * 1024) { E.toast(L.tooBig, "bad"); return; }
        fileText = await f.text();
        fileLabel.textContent = `${f.name} (${(f.size / 1024).toFixed(1)} KiB)`;
        if (nameField.input && !nameField.input.value) {
          nameField.input.value = f.name;
          nameField.value = f.name;
        }
      };
      const zone = E.h("label", { class: "drop-zone" }, fileInput, fileLabel);
      zone.addEventListener("dragover", (e) => { e.preventDefault(); zone.classList.add("over"); });
      zone.addEventListener("dragleave", () => zone.classList.remove("over"));
      zone.addEventListener("drop", async (e) => {
        e.preventDefault();
        zone.classList.remove("over");
        const f = e.dataTransfer?.files?.[0];
        if (f) await loadFile(f);
      });
      const msg = E.h("div", { class: "fmsg", role: "alert" });
      const submit = async () => {
        if (fileText == null) { msg.replaceChildren(E.callout("danger", L.pickFile)); return; }
        const fname = String(nameField.input?.value || nameField.get() || "").trim();
        if (!fname) { msg.replaceChildren(E.callout("danger", `${L.fileName}: ${L.required}`)); nameField.input?.focus(); return; }
        try {
          const x = await E.api("POST", "/api/kits/drop", { compartment: sel.compartment, intake: sel.intake, name: fname, text: fileText });
          if (!x.saved) { msg.replaceChildren(E.callout("danger", (x.problems || []).join(" / "))); return; }
          E.toast(`${L.given}: ${x.next || fname}`);
          E.$("modal").close();
          E.refreshAll();
        } catch (e) { msg.replaceChildren(E.callout("danger", e.message)); }
      };
      el.replaceChildren(compPick.el, dropPick.el, zone, nameField.el, msg, E.h("div", { class: "row end" }, E.btn(L.give, "primary", submit)));
    };
    await renderForComp();
  }

  function drawAgenda(el) {
    if (!E.S.desc?.person) {
      el.replaceChildren(E.callout("info", L.viewOnlyTitle, L.viewOnlyHint));
      return;
    }
    const allComps = E.S.desc?.compartments || [];
    if (!allComps.length) {
      el.replaceChildren(E.callout("info", L.noComp));
      return;
    }
    const comp = E.field("ui:select", { label: L.compartment, value: E.S.compartment || compartments[0] || allComps[0], options: allComps.map((c) => ({ value: c, label: c })), required: true });
    const title = E.field("ui:text-field", { label: L.agendaTitle, required: true });
    const day = E.pickField("date", { label: L.agendaAt, required: true });
    const hm = E.pickField("time", { label: L.agendaTimeOpt });
    const kind = E.field("ui:segmented", {
      label: L.agendaKind,
      value: "due",
      options: [
        { value: "due", label: L.agendaDue },
        { value: "event", label: L.agendaEvent },
        { value: "reminder", label: L.agendaReminder },
      ],
    });
    const note = E.field("ui:textarea", { label: L.agendaNote, rows: 3 });
    const msg = E.h("div", { class: "fmsg", role: "alert" });
    const pad2 = (n) => String(n).padStart(2, "0");
    const zone = (dt) => { const m = -dt.getTimezoneOffset(); return `${m >= 0 ? "+" : "-"}${pad2(Math.floor(Math.abs(m) / 60))}:${pad2(Math.abs(m) % 60)}`; };
    const submit = async () => {
      const cVal = String(comp.get() || "").trim();
      const tVal = String(title.input?.value || title.get() || "").trim();
      const dVal = String(day.input?.value || day.get() || "").trim();
      const tmVal = String(hm.input?.value || hm.get() || "").trim();
      if (!tVal) { msg.replaceChildren(E.callout("danger", `${L.agendaTitle}: ${L.required}`)); title.input?.focus(); return; }
      if (!dVal) { msg.replaceChildren(E.callout("danger", `${L.agendaAt}: ${L.required}`)); day.input?.focus(); return; }
      const atVal = tmVal ? `${dVal}T${tmVal}${zone(new Date(`${dVal}T${tmVal}`))}` : dVal;
      const action = {
        kind: "person",
        label: L.agendaAdd,
        argv: ["agenda", "add"],
        fields: [
          { name: "compartment", label: L.compartment, kind: "text", flag: "--compartment", required: true },
          { name: "title", label: L.agendaTitle, kind: "text", flag: "--title", required: true },
          { name: "at", label: L.agendaAt, kind: "text", flag: "--at", required: true },
          { name: "kind", label: L.agendaKind, kind: "text", flag: "--kind" },
          { name: "note", label: L.agendaNote, kind: "textarea", flag: "--note" },
        ],
      };
      try {
        const r = await E.api("POST", "/api/act", {
          action,
          input: {
            compartment: cVal,
            title: tVal,
            at: atVal,
            kind: kind.get() || "due",
            note: String(note.input?.value || note.get() || "").trim(),
          },
        });
        E.toast(`${E.T.done}: ${r.done}`);
        E.$("modal").close();
        E.refreshAll();
        if (E.loadPulse) E.loadPulse();
      } catch (e) { msg.replaceChildren(E.callout("danger", e.message)); }
    };
    el.replaceChildren(comp.el, title.el, E.h("div", { class: "row fields" }, day.el, hm.el), kind.el, note.el, msg, E.h("div", { class: "row end" }, E.btn(L.agendaAdd, "primary", submit)));
    setTimeout(() => title.input?.focus(), 0);
  }

  function drawDecision(el) {
    if (!E.S.desc?.person) {
      el.replaceChildren(E.callout("info", L.viewOnlyTitle, L.viewOnlyHint));
      return;
    }
    if (!compartments.length) {
      el.replaceChildren(E.callout("info", L.noComp));
      return;
    }
    const comp = E.field("ui:select", { label: L.compartment, value: (E.S.compartment && E.S.compartment !== "common" ? E.S.compartment : compartments[0]), options: compartments.map((c) => ({ value: c, label: c })), required: true });
    const kase = E.field("ui:text-field", { label: L.caseLabel, required: true, placeholder: "req-1" });
    const title = E.field("ui:text-field", { label: L.issueTitle, required: true });
    const subj = E.field("ui:text-field", { label: L.subjectLabel });
    const msg = E.h("div", { class: "fmsg", role: "alert" });
    const submit = async () => {
      const cVal = String(comp.get() || "").trim();
      const kVal = String(kase.input?.value || kase.get() || "").trim();
      const tVal = String(title.input?.value || title.get() || "").trim();
      const sVal = String(subj.input?.value || subj.get() || "").trim();
      if (!kVal) { msg.replaceChildren(E.callout("danger", `${L.caseLabel}: ${L.required}`)); kase.input?.focus(); return; }
      if (!tVal) { msg.replaceChildren(E.callout("danger", `${L.issueTitle}: ${L.required}`)); title.input?.focus(); return; }
      const action = {
        kind: "person",
        label: L.raiseBtn,
        argv: ["decisions", "raise"],
        compartment: cVal,
        fields: [
          { name: "case", label: L.caseLabel, kind: "text", required: true },
          { name: "title", label: L.issueTitle, kind: "text", flag: "--title", required: true },
          { name: "subject", label: L.subjectLabel, kind: "text", flag: "--subject" },
        ],
      };
      try {
        const r = await E.api("POST", "/api/act", { action, input: { case: kVal, title: tVal, subject: sVal } });
        E.toast(`${E.T.done}: ${r.done}`);
        E.$("modal").close();
        E.refreshAll();
        if (E.loadPulse) E.loadPulse();
      } catch (e) { msg.replaceChildren(E.callout("danger", e.message)); }
    };
    el.replaceChildren(comp.el, kase.el, title.el, subj.el, msg, E.h("div", { class: "row end" }, E.btn(L.raiseBtn, "primary", submit)));
    setTimeout(() => kase.input?.focus(), 0);
  }

  renderNav();
  wrap.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      const pbtn = pane.querySelector(".kb-btn--primary");
      if (pbtn) { e.preventDefault(); e.stopPropagation(); pbtn.click(); }
    }
  });
  wrap.append(navHost, pane);
  drawPane();
  await E.modal(L.title, wrap, [{ label: E.T.close, result: true, variant: "ghost" }], true);
}
