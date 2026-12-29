// cpt console: the small window that stays in front of other programs. It says what waits,
// takes the person's decisions and opens the console where more is needed.
//
// It is this page's: the same key, checks and actions, in a window of the browser's that
// stays on top (Document Picture-in-Picture; elsewhere a plain small window). Nothing is
// kept or decided in it. It opens folded, for what waits may be shown to whoever sees the
// screen: only counts are in sight until the person unfolds it.
import { triageBoard } from "/triage.js";

const W = {
  ja: {
    title: "cpt 小窓", waiting: (n) => `${n} 件の判断が待っています`, holds: (n) => `${n} 件を止めています`, running: (n) => `${n} 件が動いています`,
    quiet: "待っているものはありません", stale: "つながっていません。Console を確かめてください", paused: "自動更新を止めています",
    how: "内容を読んで答えを選びます。「決定して次へ」が出る件は、それを押すと確定します。",
    practice: "練習する", practiceOn: "練習中です。何を押しても、どこにも送りません。", practiceEnd: "練習を終える", practiceDone: "練習はここまでです",
    sample: { category: "練習", title: "見積書を取引先に送ってよいですか", why: "社外に出すものは、人が確かめます", impact: "「はい」なら送り、「いいえ」なら送らずに残します" },
    decide: "判断する", fold: "たたむ", ask: "頼む", tasks: "よくある仕事", noTasks: "一覧がありません", reading: "読んでいます…", more: (n) => `ほか ${n} 件は「頼む」から`, secrets: "認証情報", home: "Console を開く",
    plain: "このブラウザでは、ほかの画面の手前に固定できません（Chrome か Edge なら固定できます）", blocked: "小窓を開けませんでした。ポップアップを許可してください",
    cancel: "やめる", helper: "案内役", shown: "表示中の区画",
  },
  en: {
    title: "cpt gadget", waiting: (n) => `${n} waiting for your decision`, holds: (n) => `${n} on hold`, running: (n) => `${n} running`,
    quiet: "Nothing is waiting", stale: "Not connected: check the console", paused: "Updates are paused",
    how: "Read it and choose an answer. Where there is “Confirm & next”, pressing that settles it.",
    practice: "Practice", practiceOn: "Practice: nothing you press is sent anywhere.", practiceEnd: "End practice", practiceDone: "That was the practice",
    sample: { category: "Practice", title: "May the quote go to the client?", why: "What leaves the company is checked by a person", impact: "Yes sends it, no keeps it here" },
    decide: "Decide", fold: "Fold", ask: "Ask", tasks: "Common tasks", noTasks: "No list", reading: "Reading…", more: (n) => `${n} more: use Ask`, secrets: "Credentials", home: "Open the console",
    plain: "This browser cannot keep it in front of other windows (Chrome and Edge can)", blocked: "The window was not opened: allow pop-ups",
    cancel: "Cancel", helper: "Helper", shown: "Compartment shown",
  },
};
const SIZE = { width: 380, height: 190 };
const UNFOLDED = 560;
const TASKS = 12;

let open = null;

/// The gadget that is open, or null.
export const gadget = () => open;

export async function openGadget(E) {
  const L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  if (open) { open.win.focus(); return; }
  const pip = window.documentPictureInPicture;
  let win = null;
  try { win = pip ? await pip.requestWindow(SIZE) : window.open("", "cpt-gadget", `popup,width=${SIZE.width},height=${SIZE.height}`); } catch { /* said below */ }
  if (!win) return E.toast(L.blocked, "bad");
  // Asked twice before the first one opened: the browser has one, the last to open.
  if (open) open.end();
  open = build(E, L, win);
  if (!pip) E.toast(L.plain);
  open.show();
}

function build(E, L, win) {
  const doc = win.document;
  doc.title = L.title;
  doc.documentElement.lang = document.documentElement.lang;
  doc.head.replaceChildren(...[...document.querySelectorAll('link[rel="stylesheet"]')].map((l) => E.h("link", { rel: "stylesheet", href: l.href })));

  const note = E.h("div", { class: "gadget-note", role: "status", "aria-live": "polite" });
  let noteTimer = null;
  const say = (text, tone) => {
    note.textContent = text; note.dataset.tone = tone || "";
    clearTimeout(noteTimer); noteTimer = setTimeout(() => { note.textContent = ""; }, tone === "bad" ? 9000 : 4000);
  };
  // What needs the whole page is done there, with the person looking at it.
  const inConsole = (run) => () => { window.focus(); run(); };
  // The page's helpers, with what they show put where the person is.
  const G = Object.create(E, {
    noKeys: { value: true },
    toast: { value: say },
    modalStack: { value: (title, body, value, ok) => new Promise((resolve) => {
      const d = E.h("dialog", { class: "modal" });
      const done = (x) => { d.remove(); resolve(x); };
      d.append(E.h("div", { class: "m-head" }, E.h("h2", { text: title })), E.h("div", { class: "m-body" }, body),
        E.h("div", { class: "m-foot" }, E.btn(L.cancel, "ghost", () => done(null)), E.btn(ok?.label || L.decide, ok?.variant || "primary", () => { const x = value(); if (x !== undefined) done(x); })));
      d.addEventListener("cancel", () => done(null));
      doc.body.append(d);
      d.showModal();
    }) },
    openReview: { value: (...a) => inConsole(() => E.openReview(...a))() },
    doAction: { value: (...a) => inConsole(() => E.doAction(...a))() },
  });

  const words = E.h("p", { class: "gadget-words" });
  const shown = E.h("span", { class: "gadget-comp" });
  const face = E.h("div", { class: "gadget-face", role: "img", "aria-label": L.helper, text: "🐬" });
  const decide = E.btn(L.decide, "primary", () => unfold(!board));
  const place = E.h("div", { class: "gadget-board", hidden: true });
  // The same controls on a made-up question: nothing of it reaches the console.
  const rehearsal = () => {
    let left = [{ id: "practice", category_label: L.sample.category, tone: "info", title: L.sample.title,
      brief: { summary: L.sample.title, why: L.sample.why, impact: L.sample.impact }, actions: [{ kind: "answer", label: L.practice, options: ["yes", "no"] }] }];
    const nothing = { value: () => {} };
    return triageBoard(Object.create(G, {
      api: { value: async (method) => { if (method === "GET") return { person: true, items: left }; left = []; return { done: L.practiceDone }; } },
      refreshAll: nothing, loadPulse: nothing, reload: nothing, doAction: nothing, openReview: nothing,
    }));
  };
  const shelf = E.h("div", { class: "gadget-tasks", hidden: true });
  let board = null;

  // Room for what is unfolded, at the width it has. The browser holds such a window to a
  // quarter of the screen by narrowing it too: so no taller than that.
  const fit = () => {
    const frame = win.outerHeight - win.innerHeight, most = Math.floor((screen.availWidth * screen.availHeight * 0.25) / win.outerWidth);
    const want = frame + (board || !shelf.hidden ? UNFOLDED : SIZE.height);
    try { win.resizeTo(win.outerWidth, Math.min(want, most)); } catch { /* it scrolls */ }
  };
  const unfold = (on, practice = false) => {
    board = !on ? null : practice ? rehearsal() : triageBoard(G);
    place.hidden = !on;
    place.replaceChildren(...(on ? [
      E.h("div", { class: "gadget-how", "data-practice": practice ? "" : undefined }, E.h("span", { text: practice ? L.practiceOn : L.how }),
        E.btn(practice ? L.practiceEnd : L.practice, "ghost", () => unfold(true, !practice), { small: true })),
      board.el] : []));
    if (on) { shelf.hidden = true; board.load(); }
    fit();
    show();
  };
  // cpt's own list of what it can be asked (cpt do without words); choosing one only opens
  // its plan in the console, where the person starts it.
  const listTasks = async () => {
    if (board) unfold(false);
    shelf.hidden = !shelf.hidden;
    fit();
    if (shelf.hidden) return;
    shelf.replaceChildren(E.h("p", { text: L.reading }));
    try {
      const v = await E.planTask({ what: "" });
      const all = v.tasks || [], tasks = all.slice(0, TASKS);
      shelf.replaceChildren(...(tasks.length ? tasks.map((t) => E.btn(t.title, "secondary", inConsole(() => E.openRequest("do", { task: t.task, what: t.title })), { small: true })) : [E.h("p", { text: L.noTasks })]),
        ...(all.length > TASKS ? [E.h("p", { text: L.more(all.length - TASKS) })] : []));
    } catch (e) { shelf.hidden = true; fit(); say(e.message, "bad"); }
  };

  const show = () => {
    const p = E.S.pulse;
    const mood = E.S.paused ? "off" : E.S.pulseError || !p ? "off" : p.waiting ? "wait" : p.holds ? "hold" : p.running ? "busy" : "rest";
    face.dataset.mood = mood;
    words.textContent = E.S.paused ? L.paused : E.S.pulseError ? L.stale : !p ? "…" : p.waiting ? L.waiting(p.waiting) : p.holds ? L.holds(p.holds) : p.running ? L.running(p.running) : L.quiet;
    shown.textContent = E.S.compartment || "";
    shown.title = L.shown;
    shown.hidden = !E.S.compartment;
    // Always there, so that it is found before anything waits.
    decide.textContent = board ? L.fold : p?.waiting ? `${L.decide} (${p.waiting})` : L.decide;
    decide.classList.toggle("kb-btn--primary", !!board || !!p?.waiting);
    decide.classList.toggle("kb-btn--secondary", !board && !p?.waiting);
    // The look the person chose, as the page has it now.
    for (const k of Object.keys(doc.documentElement.dataset)) delete doc.documentElement.dataset[k];
    Object.assign(doc.documentElement.dataset, document.documentElement.dataset);
    doc.documentElement.style.cssText = document.documentElement.style.cssText;
  };

  doc.body.className = "gadget";
  doc.body.replaceChildren(
    E.h("header", { class: "gadget-head" }, face, E.h("div", { class: "gadget-bubble" }, words, shown)),
    E.h("div", { class: "gadget-acts" }, decide,
      E.btn(L.ask, "secondary", inConsole(() => E.openRequest("do"))),
      E.btn(L.tasks, "secondary", listTasks),
      E.btn(L.secrets, "ghost", inConsole(() => E.openSettings("connectors"))),
      E.btn(L.home, "ghost", inConsole(() => {}))),
    note, shelf, place);

  const end = () => {
    if (open?.win === win) open = null;
    clearTimeout(noteTimer);
    window.removeEventListener("pagehide", close);
  };
  // The page is what answers its buttons: without it the window goes too.
  const close = () => win.close();
  window.addEventListener("pagehide", close);
  win.addEventListener("pagehide", end);
  return { win, end, show, changed: () => { show(); if (board) board.load(); } };
}
