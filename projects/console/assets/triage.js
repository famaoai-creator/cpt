// cpt console: decision briefs (why a human is asked) and Fast-Triage Mode (q).
// Helps humans understand what is being asked at a glance and clear waiting items quickly.

const W = {
  ja: {
    title: "判断待ちトリアージ",
    emptyTitle: "すべて判断済みです",
    emptyDesc: "現在、あなたの判断を待っている項目はありません。",
    briefHead: "確認する内容",
    why: "なぜ人の判断が必要か",
    impact: "実行するとどうなるか",
    target: "対象",
    from: "依頼元",
    since: "経過",
    prev: "前へ",
    skip: "あとで (s)",
    next: "次へ →",
    progress: (i, n) => `${i} / ${n} 件`,
    submitNext: "決定して次へ (⌘⏎)",
    noteOpt: "補足・理由（任意）",
    reasonReq: "理由（必須）",
    viewOnlyTitle: "見るだけモードです",
    viewOnlyDesc: "端末で cpt-console gui を起動すると、ここから直接判断・承認できます。",
    raw: "元のデータ",
    done: "処理しました",
    openReview: "成果物を開いてレビュー",
    openVerdict: "判定フォームを開く",
    hintKeys: "数字キー 1–5 で選択 · s でスキップ · ⌘⏎ で確定 · Esc で閉じる",
    waitingAgo: (t) => `${t}待ち`,
    now: "たった今",
    mins: (m) => `${m}分`,
    hours: (h) => `${h}時間`,
    days: (d) => `${d}日`,
    required: "必須です",
  },
  en: {
    title: "Fast-Triage Queue",
    emptyTitle: "All caught up",
    emptyDesc: "Nothing is currently waiting for your decision.",
    briefHead: "Request details",
    why: "Why human judgment is needed",
    impact: "What happens next",
    target: "Target",
    from: "From",
    since: "Waiting",
    prev: "Prev",
    skip: "Skip (s)",
    next: "Next →",
    progress: (i, n) => `${i} of ${n}`,
    submitNext: "Confirm & next (⌘⏎)",
    noteOpt: "Note / reason (optional)",
    reasonReq: "Reason (required)",
    viewOnlyTitle: "View-only mode",
    viewOnlyDesc: "Start cpt-console gui at a terminal to submit decisions and accepts from here.",
    raw: "Raw data",
    done: "Done",
    openReview: "Open artifact to review",
    openVerdict: "Open verdict form",
    hintKeys: "Keys 1–5 pick · s skips · ⌘⏎ submits · Esc closes",
    waitingAgo: (t) => `waiting ${t}`,
    now: "just now",
    mins: (m) => `${m}m`,
    hours: (h) => `${h}h`,
    days: (d) => `${d}d`,
    required: "Required",
  },
};

const CHOICE_JA = {
  yes: "はい (yes)",
  no: "いいえ (no)",
  accept: "受け入れる (accept)",
  rework: "差し戻す (rework)",
  reject: "却下 (reject)",
  approve: "承認 (approve)",
  deny: "拒否 (deny)",
  agree: "同意 (agree)",
  disagree: "不同意 (disagree)",
  overturn: "覆す (overturn)",
  change: "変更する (change)",
  apply: "適用する (apply)",
  "by-hand": "ひとつずつ任せる (by-hand)",
  autonomous: "日々の判断を任せる (autonomous)",
};

const CHOICE_EN = {
  yes: "Yes (yes)",
  no: "No (no)",
  accept: "Accept (accept)",
  rework: "Rework (rework)",
  reject: "Reject (reject)",
  approve: "Approve (approve)",
  deny: "Deny (deny)",
  agree: "Agree (agree)",
  disagree: "Disagree (disagree)",
  overturn: "Overturn (overturn)",
  change: "Change (change)",
};

export function choiceDisplay(locale, value) {
  const s = String(value);
  const map = locale === "en" ? CHOICE_EN : CHOICE_JA;
  return map[s] || s;
}

export function waitAge(E, isoOrUnix) {
  if (!isoOrUnix) return null;
  const L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  const ms = typeof isoOrUnix === "number" ? (isoOrUnix < 1e11 ? isoOrUnix * 1000 : isoOrUnix) : Date.parse(isoOrUnix);
  if (isNaN(ms)) return null;
  const mins = Math.max(0, Math.floor((Date.now() - ms) / 60000));
  const label = mins < 1 ? L.now : mins < 60 ? L.mins(mins) : mins < 1440 ? L.hours(Math.floor(mins / 60)) : L.days(Math.floor(mins / 1440));
  const tone = mins >= 120 ? "danger" : mins >= 30 ? "warning" : "neutral";
  return { label: L.waitingAgo(label), tone, mins };
}

export function renderDecisionBrief(E, brief) {
  if (!brief || !brief.summary) return null;
  const L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  const age = waitAge(E, brief.since);
  const meta = [];
  if (brief.compartment) meta.push(E.kb("ui:badge", { label: brief.compartment, tone: "info" }));
  if (brief.from) meta.push(E.kb("ui:badge", { label: `${L.from}: ${brief.from}`, tone: "neutral" }));
  if (age) meta.push(E.h("span", { class: "wait-chip", "data-tone": age.tone, title: brief.since || "" }, `⏱ ${age.label}`));
  if (brief.target) meta.push(E.h("code", { class: "mono decision-target", text: brief.target }));

  const details = [];
  if (brief.why) {
    details.push(E.h("div", { class: "decision-brief-row" }, E.h("span", { class: "decision-brief-k", text: L.why }), E.h("span", { text: brief.why })));
  }
  if (brief.impact) {
    details.push(E.h("div", { class: "decision-brief-row" }, E.h("span", { class: "decision-brief-k", text: L.impact }), E.h("span", { text: brief.impact })));
  }

  return E.h("section", { class: "decision-brief", "aria-label": L.briefHead },
    E.h("div", { class: "decision-brief-head" },
      E.h("span", { class: "decision-brief-eyebrow", text: L.briefHead }),
      meta.length ? E.h("div", { class: "decision-brief-meta" }, meta) : null),
    E.h("div", { class: "decision-brief-summary", text: brief.summary }),
    details.length ? E.h("div", { class: "decision-brief-rows" }, details) : null);
}

/// What waits, one at a time, with the controls that decide it. `load` reads it again: an
/// item the person is at stays as it is on the screen while it is still waiting unchanged.
export function triageBoard(E) {
  const loc = E.S.desc?.config.locale === "en" ? "en" : "ja";
  const L = W[loc];
  let data = {}, items = [], idx = 0, drawn = null, asked = 0;
  const wrap = E.h("div", { class: "triage" });
  const keyHandlers = [];
  const drafts = new Map(), sending = new Set();

  const load = async () => {
    const mine = ++asked;
    const comp = E.S.compartment ? `?compartment=${encodeURIComponent(E.S.compartment)}` : "";
    let next;
    try { next = await E.api("GET", `/api/triage${comp}`); } catch (e) { if (mine === asked) E.toast(e.message, "bad"); return false; }
    // Read before a later question or a decision: it may still list what was decided.
    if (mine !== asked || sending.size) return true;
    const at = items[idx];
    data = next;
    items = next.items || [];
    const still = at ? items.findIndex((x) => x.id === at.id) : -1;
    idx = still >= 0 ? still : Math.min(idx, Math.max(0, items.length - 1));
    if (still >= 0 && drawn === JSON.stringify(items[idx])) progress();
    else draw();
    return true;
  };

  // True once it is decided. Each item is sent once; meanwhile the person may go on to another.
  const runAct = async (act, input) => {
    const submitted = items[idx];
    if (!submitted || sending.has(submitted)) return false;
    sending.add(submitted);
    try {
      if (act.argv?.[0] === "ext" && act.argv?.[1] === "accept") {
        act = await (await import("/accept.js")).askAccept(E);
        if (!act) return false;
      } else if (act.confirm && act.tone === "bad") {
        const ok = await E.modalStack(act.label, E.callout("warning", act.confirm), () => true, { label: act.label, variant: "danger" });
        if (!ok) return false;
      }
      const r = await E.api("POST", "/api/act", { action: act, input: input || {} });
      E.toast(`${L.done}: ${r.done || act.label}`);
    } catch (e) {
      E.toast(e.message, "bad");
      return false;
    } finally { sending.delete(submitted); }
    asked++;
    const at = items[idx];
    items = items.filter((x) => x !== submitted);
    if (at !== submitted) { idx = items.indexOf(at); progress(); } // what is being written there stays
    else { idx = Math.min(idx, Math.max(0, items.length - 1)); draw(); }
    if (act.argv?.[0] === "ext" && act.argv?.[1] === "accept") {
      await E.reload();
    } else {
      E.refreshAll();
      if (E.loadPulse) E.loadPulse();
    }
    return true;
  };
  const progress = () => { const p = wrap.querySelector(".triage-progress"); if (p) p.textContent = L.progress(idx + 1, items.length); };
  const step = (by) => { if (items.length > 1) { idx = (idx + by + items.length) % items.length; draw(); } };

  const draw = () => {
    // Before the controls are built: a kept draft moves into them. The gadget has its own document.
    const active = wrap.ownerDocument.activeElement;
    const focused = wrap.contains(active) ? active : null;
    keyHandlers.length = 0;
    drawn = items.length ? JSON.stringify(items[idx]) : null;
    if (!items.length) {
      wrap.replaceChildren(
        E.h("div", { class: "triage-empty" },
          E.kb("ui:empty-state", { title: L.emptyTitle, description: L.emptyDesc })));
      return;
    }
    const item = items[idx];
    const age = waitAge(E, item.since || item.brief?.since);
    const header = E.h("div", { class: "triage-top" },
      E.h("span", { class: "triage-progress", text: L.progress(idx + 1, items.length) }),
      E.kb("ui:badge", { label: item.category_label || item.category, tone: item.tone === "bad" ? "danger" : item.tone === "warn" ? "warning" : "info" }),
      item.compartment ? E.kb("ui:badge", { label: item.compartment, tone: "neutral" }) : null,
      age ? E.h("span", { class: "wait-chip", "data-tone": age.tone }, `⏱ ${age.label}`) : null,
      E.h("div", { class: "triage-nav" },
        E.btn(L.prev, "ghost", () => step(-1), { small: true }),
        E.btn(keyed(E, 0, L.skip), "ghost", () => step(1), { small: true })));

    const brief = item.brief || { summary: item.title || "", compartment: item.compartment || undefined, since: item.since || undefined };
    const briefEl = renderDecisionBrief(E, brief);
    const controls = buildControls(E, L, loc, item, data.person, runAct, keyHandlers, drafts);
    const raw = item.detail != null
      ? E.kb("ui:disclosure", { summary: L.raw }, E.kb("ui:code", { code: JSON.stringify(item.detail, null, 2), language: "json" }))
      : null;
    const footerHint = E.h("div", { class: "triage-foot-hint", text: L.hintKeys });

    wrap.replaceChildren(header, briefEl, controls, raw, footerHint);
    if (focused && wrap.contains(focused)) focused.focus({ preventScroll: true });
  };

  return { el: wrap, load, step, count: () => items.length, keys: () => keyHandlers.length, press: (n) => keyHandlers[n] && (keyHandlers[n](), true) };
}

export async function openTriage(E) {
  const L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  const board = triageBoard(E);
  if (!(await board.load())) return;
  const wrap = board.el;

  const onKey = (e) => {
    const d = E.$("modal");
    // Closed, or the dialog now shows another form: keys must not decide what is out of sight.
    if (!d.open || !wrap.isConnected) { document.removeEventListener("keydown", onKey); return; }
    if (e.isComposing || (e.key === "Enter" && e.repeat)) return;
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      const submit = wrap.querySelector("[data-triage-submit]");
      if (submit) { e.preventDefault(); submit.click(); }
      return;
    }
    if (e.target.closest("input, textarea, select")) return;
    if (e.key === "s" || e.key === "ArrowRight") {
      if (board.count() > 1) { e.preventDefault(); board.step(1); }
      return;
    }
    if (e.key === "ArrowLeft") {
      if (board.count() > 1) { e.preventDefault(); board.step(-1); }
      return;
    }
    const num = Number(e.key);
    if (num >= 1 && num <= 5 && board.press(num - 1)) e.preventDefault();
  };
  document.addEventListener("keydown", onKey);
  const closed = E.modal(L.title, wrap, [{ label: E.T.close, result: true, variant: "ghost" }], true);
  // The dialog puts the person in its first field, where the keys it names are typed text.
  if (board.keys()) { wrap.tabIndex = -1; wrap.focus({ preventScroll: true }); }
  await closed;
  document.removeEventListener("keydown", onKey);
}

// A button's label with its key, where the board has the keys (the gadget has none: a stray
// key in a window that lies over other programs would decide).
function keyed(E, n, label) {
  if (E.noKeys) return label.replace(/ \((⌘⏎|s)\)$/, "");
  return n ? `[${n}] ${label}` : label;
}

function buildControls(E, L, loc, item, canPerson, runAct, keyHandlers, drafts) {
  const actions = (item.actions || []).filter((a) => a.kind !== "copy");
  const box = E.h("div", { class: "triage-controls" });

  // Work deliverables: open full review workspace first, or verdict form.
  const reviewAct = actions.find((a) => a.kind === "review");
  if (reviewAct) {
    const verdictAct = actions.find((a) => a.kind === "person" || a.kind === "terminal");
    const openBtn = E.btn(keyed(E, 1, L.openReview), "primary", () => {
      E.$("modal").close();
      E.openReview(reviewAct.compartment, reviewAct.work);
    });
    keyHandlers.push(() => openBtn.click());
    const row = E.h("div", { class: "row" }, openBtn);
    if (verdictAct) {
      const vBtn = E.btn(keyed(E, 2, verdictAct.label || L.openVerdict), "secondary", () => {
        E.$("modal").close();
        E.doAction(verdictAct, { detail: item.detail });
      });
      keyHandlers.push(() => vBtn.click());
      row.append(vBtn);
    }
    box.append(row);
    return box;
  }

  if (!canPerson && !actions.some((a) => a.kind === "answer")) {
    box.append(E.callout("info", L.viewOnlyTitle, L.viewOnlyDesc));
    const btns = (item.actions || []).map((a, i) => {
      const b = E.btn(i < 5 ? keyed(E, i + 1, a.label) : a.label, a.kind === "terminal" ? "primary" : "secondary", () => E.doAction(a));
      if (i < 5) keyHandlers.push(() => b.click());
      return b;
    });
    if (btns.length) box.append(E.h("div", { class: "row" }, btns));
    return box;
  }

  // Multiple parallel person actions with no required fields (e.g. Agree/Disagree or Accept/Decline)
  const simplePairs = actions.filter((a) => (a.kind === "person" || a.kind === "answer") && !(a.fields || []).some((f) => f.required));
  if (actions.length >= 2 && simplePairs.length === actions.length) {
    const hasNote = actions.some((a) => (a.fields || []).some((f) => f.name === "note" || f.name === "reason"));
    const noteField = hasNote ? E.field("ui:text-field", { label: L.noteOpt }) : null;
    if (noteField) box.append(noteField.el);
    const btnRow = E.h("div", { class: "row triage-pair" });
    actions.forEach((act, i) => {
      const variant = act.tone === "bad" ? "danger" : act.tone === "ok" || i === 0 ? "primary" : "secondary";
      const label = i < 5 ? keyed(E, i + 1, act.label) : act.label;
      const b = E.btn(label, variant, async () => {
        const input = {};
        if (noteField) {
          const val = noteField.get().trim();
          const targetField = (act.fields || []).find((f) => f.name === "note" || f.name === "reason");
          if (targetField && val) input[targetField.name] = val;
        }
        await runAct(act, input);
      });
      if (i === 0) b.dataset.triageSubmit = "1";
      if (i < 5) keyHandlers.push(() => b.click());
      btnRow.append(b);
    });
    box.append(btnRow);
    return box;
  }

  // Single primary action (person or answer)
  const primary = actions[0];
  if (!primary) return box;

  if (item.detail?.decides && primary.kind === "person") {
    box.append(E.btn(primary.label, "primary", () => E.doAction(primary, { detail: item.detail })));
    return box;
  }
  const memo = canPerson && E.memoReply(item, primary, runAct, drafts, !E.noKeys);
  if (memo) {
    box.append(memo);
    return box;
  }

  if (primary.kind === "answer") {
    const opts = primary.options || [];
    let chosen = "";
    const note = E.field("ui:text-field", { label: L.noteOpt });
    const text = !opts.length ? E.field("ui:textarea", { label: primary.label, rows: 4, required: true }) : null;
    const msg = E.h("div", { class: "fmsg", role: "alert" });
    const submitBtn = E.btn(keyed(E, 0, L.submitNext), "primary", async () => {
      if (opts.length) {
        if (!chosen) { msg.replaceChildren(E.callout("danger", L.required)); return; }
        await runAct(primary, { word: chosen, note: note.get().trim() });
      } else {
        const v = text.get().trim();
        if (!v) { msg.replaceChildren(E.callout("danger", L.required)); text.input?.focus(); return; }
        await runAct(primary, { word: v, note: "" });
      }
    });
    submitBtn.dataset.triageSubmit = "1";
    if (opts.length && opts.length <= 5) {
      const pills = E.h("div", { class: "triage-choices" });
      const pillEls = opts.map((o, i) => {
        const pb = E.btn(keyed(E, i + 1, choiceDisplay(loc, o)), "secondary", () => {
          chosen = o;
          pillEls.forEach((el, j) => el.classList.toggle("kb-btn--primary", j === i));
          pillEls.forEach((el, j) => el.classList.toggle("kb-btn--secondary", j !== i));
        });
        keyHandlers.push(() => pb.click());
        return pb;
      });
      pills.append(...pillEls);
      box.append(pills, note.el, msg, E.h("div", { class: "row end" }, submitBtn));
    } else if (opts.length) {
      const sel = E.field("ui:select", { label: primary.label, options: E.opts(opts, opts.map((o) => choiceDisplay(loc, o))) }, (v) => { chosen = v; });
      chosen = opts[0] || "";
      box.append(sel.el, note.el, msg, E.h("div", { class: "row end" }, submitBtn));
    } else {
      box.append(text.el, msg, E.h("div", { class: "row end" }, submitBtn));
    }
    return box;
  }

  if (primary.kind === "person") {
    const fields = primary.fields || [];
    // Fast inline choice if single required choice field (+ optional note)
    const reqFields = fields.filter((f) => f.required);
    if (reqFields.length === 1 && reqFields[0].kind === "choice" && (reqFields[0].options || []).length <= 5) {
      const cf = reqFields[0];
      const optFields = fields.filter((f) => !f.required);
      let chosen = "";
      const pills = E.h("div", { class: "triage-choices" });
      const pillEls = (cf.options || []).map((o, i) => {
        const pb = E.btn(keyed(E, i + 1, choiceDisplay(loc, o)), "secondary", () => {
          chosen = o;
          pillEls.forEach((el, j) => el.classList.toggle("kb-btn--primary", j === i));
          pillEls.forEach((el, j) => el.classList.toggle("kb-btn--secondary", j !== i));
        });
        keyHandlers.push(() => pb.click());
        return pb;
      });
      pills.append(...pillEls);
      const extraInputs = {};
      for (const ef of optFields) {
        extraInputs[ef.name] = E.writtenField({ ...ef, value: "" }, ef.kind === "textarea" ? { label: ef.label, rows: 2 } : { label: ef.label });
      }
      const msg = E.h("div", { class: "fmsg", role: "alert" });
      const submitBtn = E.btn(keyed(E, 0, L.submitNext), "primary", async () => {
        if (!chosen) { msg.replaceChildren(E.callout("danger", `${cf.label}: ${L.required}`)); return; }
        const input = { [cf.name]: chosen };
        for (const ef of optFields) {
          const val = String(extraInputs[ef.name].get() ?? "").trim();
          if (val) input[ef.name] = val;
        }
        await runAct(primary, input);
      });
      submitBtn.dataset.triageSubmit = "1";
      box.append(pills, ...Object.values(extraInputs).map((x) => x.el), msg, E.h("div", { class: "row end" }, submitBtn));
      return box;
    }

    if (!reqFields.length) {
      const b = E.btn(keyed(E, 1, `${primary.label} (⌘⏎)`), primary.tone === "bad" ? "danger" : "primary", () => runAct(primary, {}));
      b.dataset.triageSubmit = "1";
      keyHandlers.push(() => b.click());
      box.append(E.h("div", { class: "row" }, b));
      return box;
    }

    // Fallback: open full action form for complex multi-field actions
    const openFormBtn = E.btn(keyed(E, 1, primary.label), "primary", () => E.doAction(primary, { detail: item.detail }));
    openFormBtn.dataset.triageSubmit = "1";
    keyHandlers.push(() => openFormBtn.click());
    box.append(E.h("div", { class: "row" }, openFormBtn));
    return box;
  }

  const fb = E.btn(keyed(E, 1, primary.label), "secondary", () => E.doAction(primary, { detail: item.detail }));
  keyHandlers.push(() => fb.click());
  box.append(E.h("div", { class: "row" }, fb));
  return box;
}
