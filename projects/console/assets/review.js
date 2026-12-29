// cpt console: artifact review workspace & criteria checklist.
// Every save creates one new review round (never overwriting past rounds).

const W = {
  ja: {
    title: "レビュー",
    comment: "選んだ文にコメント",
    lineComment: "この行にコメント",
    whole: "（行全体）",
    note: "コメント",
    save: "レビューを保存（新しい回）",
    saved: "保存しました：第{n}回",
    savedPromptTitle: "レビュー第{n}回を保存しました",
    savedPromptBody: "この内容で作業を差し戻しますか？（端末・コマンドから後で行うこともできます）",
    reworkNow: "この内容で差し戻す",
    rendered: "HTML プレビュー",
    modeEdit: "編集・コメント",
    modePreview: "プレビュー",
    modeSplit: "並べて表示",
    history: "これまでのレビュー",
    round: "回",
    at: "いつ",
    comments: "コメント",
    edits: "修正",
    answered: "対応",
    yes: "済",
    no: "未",
    none: "まだありません",
    viewOnly: "見るだけです（端末で cpt-console gui を起動すると保存できます）",
    pick: "直したい行の中で文を選んでから押してください",
    nothing: "コメントも修正もありません",
    note2: "差し戻しの理由（最新の回から）",
    hint: "行をクリックして直接直すか、文を選んでコメントします（行右端の 💬 でも追加できます）。保存すると新しい回として残り、前の回は上書きしません。",
    unsaved: (e, c) => `未保存: 修正 ${e} · コメント ${c}`,
    editedMark: "編集済",
    criteria: "受理条件・確認項目",
    answerYes: "はい (yes)",
    answerNo: "いいえ (no)",
    answerUnset: "未回答",
    artifactTag: "成果物",
    checkTag: "検査",
    askTag: "質問",
    verdictTitle: "最終判定",
    verdictAccept: "✓ 受け入れる (accept)",
    verdictRework: "↺ 差し戻す (rework)",
    verdictReject: "✕ 却下 (reject)",
    verdictNote: "判定メモ（差し戻し時は直し方を記入）",
    verdictDone: "判定を記録しました",
    remove: "外す",
    missingReviewsTitle: "レビュー履歴の保存先（reviews）が未設定です",
    missingReviewsHint: "このコンパートメントのラベルに [intake.reviews] kind = \"drop\" を追加すると、レビューの保存・差し戻しができるようになります。",
    openCompSettings: "コンパートメント設定を開く",
    statusLabel: (s) => ({ delivered: "レビュー待ち", accepted: "受け入れ済み", open: "制作中", rejected: "却下" }[s] || s),
  },
  en: {
    title: "Review",
    comment: "Comment on selection",
    lineComment: "Comment on this line",
    whole: "(whole line)",
    note: "Comment",
    save: "Save review (new round)",
    saved: "Saved: round {n}",
    savedPromptTitle: "Saved review round {n}",
    savedPromptBody: "Send this work back for rework with this review round now?",
    reworkNow: "Send back (rework) now",
    rendered: "HTML preview",
    modeEdit: "Edit & comment",
    modePreview: "Preview",
    modeSplit: "Side by side",
    history: "Rounds so far",
    round: "Round",
    at: "At",
    comments: "Comments",
    edits: "Edits",
    answered: "Answered",
    yes: "yes",
    no: "no",
    none: "None yet",
    viewOnly: "View only (start cpt-console gui at a terminal to save)",
    pick: "Select text inside one line first (or click 💬 on a line)",
    nothing: "No comment and no edit",
    note2: "Rework note (from the latest round)",
    hint: "Click any line to edit it directly, or select text (or click 💬) to comment. Saving creates a new round; earlier rounds are never overwritten.",
    unsaved: (e, c) => `Unsaved: ${e} edits · ${c} comments`,
    editedMark: "edited",
    criteria: "Acceptance criteria",
    answerYes: "Yes (yes)",
    answerNo: "No (no)",
    answerUnset: "Unanswered",
    artifactTag: "artifact",
    checkTag: "check",
    askTag: "question",
    verdictTitle: "Verdict",
    verdictAccept: "✓ Accept",
    verdictRework: "↺ Rework",
    verdictReject: "✕ Reject",
    verdictNote: "Verdict note (what to fix when sending back)",
    verdictDone: "Verdict recorded",
    remove: "Remove",
    missingReviewsTitle: "Review drop source (reviews) is not configured",
    missingReviewsHint: "Add [intake.reviews] kind = \"drop\" to this compartment's label so review rounds can be saved.",
    openCompSettings: "Open compartment settings",
    statusLabel: (s) => ({ delivered: "Ready for review", accepted: "Accepted", open: "In progress", rejected: "Rejected" }[s] || s),
  },
};

export function renderCriteriaChecklist(E, criteria, answerField) {
  const loc = E.S.desc?.config.locale === "en" ? "en" : "ja";
  const R = W[loc];
  const list = Array.isArray(criteria) ? criteria : [];
  if (!list.length) return null;

  const state = new Map();
  // Seed from existing answerField text (`0=yes\n2=no`)
  if (answerField) {
    const raw = String(answerField.get() || "");
    for (const line of raw.split("\n")) {
      const m = /^\s*(\d+)\s*=\s*(yes|no)\s*$/i.exec(line);
      if (m) state.set(Number(m[1]), m[2].toLowerCase());
    }
  }
  const sync = () => {
    if (!answerField) return;
    const lines = [...state.entries()].sort((a, b) => a[0] - b[0]).filter(([, v]) => v === "yes" || v === "no").map(([i, v]) => `${i}=${v}`);
    const val = lines.join("\n");
    answerField.value = val;
    if (answerField.input) answerField.input.value = val;
  };

  const rows = list.map((c, i) => {
    const kind = c?.kind || "check";
    const spec = typeof c?.spec === "string" ? c.spec : JSON.stringify(c?.spec ?? "");
    const isAsk = kind === "ask" || kind === "question";
    const tagLabel = kind === "artifact" ? R.artifactTag : isAsk ? R.askTag : R.checkTag;
    if (!isAsk) {
      return E.h("div", { class: "rv-crit-row" },
        E.kb("ui:badge", { label: `[${i}] ${tagLabel}`, tone: "neutral" }),
        E.h("code", { class: "mono rv-crit-spec", text: spec }));
    }
    const seg = E.field("ui:segmented", {
      label: `[${i}] ${spec}`,
      hide_label: true,
      value: state.get(i) || "",
      options: [
        { value: "", label: R.answerUnset },
        { value: "yes", label: R.answerYes },
        { value: "no", label: R.answerNo },
      ],
    }, (v) => {
      if (v) state.set(i, v); else state.delete(i);
      sync();
    });
    return E.h("div", { class: "rv-crit-row rv-crit-ask" },
      E.h("div", { class: "rv-crit-q" },
        E.kb("ui:badge", { label: `[${i}] ${tagLabel}`, tone: "info" }),
        E.h("span", { text: spec })),
      seg.el);
  });

  return E.h("div", { class: "rv-criteria" }, rows);
}

export async function openReview(E, c, w) {
  const loc = E.S.desc?.config.locale === "en" ? "en" : "ja";
  const R = W[loc];
  const q = `compartment=${encodeURIComponent(c)}&work=${encodeURIComponent(w)}`;
  const fetchView = async () => E.api("GET", `/api/review?${q}`);
  let v;
  try {
    v = await fetchView();
  } catch (e) {
    const msg = String(e?.message || e);
    if (msg.includes("[intake.reviews]")) {
      const goBtn = E.btn(R.openCompSettings, "primary", () => {
        if (E.$("modal").open) E.$("modal").close();
        E.openSettings("compartments", c);
      });
      await E.modal(`${R.title}: ${w}`, [
        E.callout("warning", R.missingReviewsTitle, `${R.missingReviewsHint}\n\n${msg}`),
        E.h("div", { class: "row end" }, goBtn),
      ], [{ label: E.T.close, result: true, variant: "ghost" }]);
      return;
    }
    E.toast(msg, "bad");
    return;
  }

  const root = E.h("div", { class: "rv-root" });
  const criteriaBox = { value: "", get: () => criteriaBox.value };

  const renderWorkspace = (viewData, justSavedRound = null) => {
    v = viewData;
    const edits = new Map();
    const comments = [];
    const lineBadges = new Map();
    const blocks = E.h("div", { class: "rv-blocks" });
    const cmts = E.h("ol", { class: "rv-comments" });
    const unsavedPill = E.h("span", { class: "rv-unsaved", hidden: true });
    const saveBtnRef = { el: null };

    const updateStatus = () => {
      const ne = edits.size, nc = comments.length;
      if (ne || nc) {
        unsavedPill.hidden = false;
        unsavedPill.textContent = R.unsaved(ne, nc);
      } else {
        unsavedPill.hidden = true;
      }
      if (saveBtnRef.el) saveBtnRef.el.disabled = !ne && !nc;
      for (const [line, badge] of lineBadges.entries()) {
        const cnt = comments.filter((x) => x.line === line).length;
        const ed = edits.has(line);
        badge.textContent = [ed ? R.editedMark : "", cnt ? `💬 ${cnt}` : ""].filter(Boolean).join(" · ");
        badge.hidden = !ed && !cnt;
      }
    };

    const drawComments = () => {
      cmts.replaceChildren(...comments.map((x, i) => E.h("li", {},
        E.h("code", { class: "mono", text: `L${x.line}` }), " ",
        E.h("q", { text: x.quote || R.whole }), " — ", x.note, " ",
        E.btn(R.remove, "ghost", () => { comments.splice(i, 1); drawComments(); updateStatus(); }, { small: true }))));
      updateStatus();
    };

    const addCommentFor = async (line, quote, el) => {
      const note = E.field("ui:textarea", { label: R.note, rows: 3, required: true });
      const text = await E.modalStack(R.comment, [E.h("blockquote", { class: "rv-quote", text: quote || R.whole }), note.el], () => note.get().trim() || undefined);
      if (!text) return;
      comments.push({ line, quote, note: text });
      el.classList.add("rv-commented");
      drawComments();
    };

    for (const b of v.blocks) {
      if (b.kind === "meta") {
        blocks.append(E.h("div", { class: "rv-line rv-line-meta" }, E.h("span", { class: "rv-ln", text: String(b.line) }), E.h("div", { class: "rv-meta", text: b.prefix })));
        continue;
      }
      const el = E.h("div", { class: `rv-b rv-${b.kind}`, "data-line": String(b.line), spellcheck: "false", text: b.text });
      if (v.can_save) {
        el.contentEditable = "plaintext-only";
        if (el.contentEditable !== "plaintext-only") el.contentEditable = "true";
        el.addEventListener("keydown", (e) => { if (e.key === "Enter") e.preventDefault(); });
        el.addEventListener("input", () => {
          const t = el.textContent.replace(/\s*\n\s*/g, " ");
          if (t === b.text) edits.delete(b.line); else edits.set(b.line, t);
          el.classList.toggle("rv-edited", edits.has(b.line));
          updateStatus();
        });
      }
      const badge = E.h("span", { class: "rv-line-badge", hidden: true });
      lineBadges.set(b.line, badge);
      const lineCmtBtn = v.can_save ? E.btn("💬", "ghost", () => addCommentFor(b.line, "", el), { small: true, class: "kb-btn kb-btn--ghost kb-btn--sm rv-line-cmt", "aria-label": R.lineComment, title: R.lineComment }) : null;
      blocks.append(E.h("div", { class: "rv-line" },
        E.h("span", { class: "rv-ln", text: String(b.line) }),
        el,
        badge,
        lineCmtBtn));
    }

    let picked = null;
    const take = () => {
      const sel = window.getSelection();
      const of = (n) => (n && (n.nodeType === 1 ? n : n.parentElement))?.closest?.(".rv-b");
      const a = sel && of(sel.anchorNode), f = sel && of(sel.focusNode);
      picked = a && a === f && blocks.contains(a) ? { line: Number(a.dataset.line), quote: sel.toString().trim(), el: a } : null;
    };
    const commentBtn = E.btn(R.comment, "secondary", async () => {
      if (!picked) take();
      const p = picked;
      picked = null;
      if (!p) { E.toast(R.pick, "warn"); return; }
      await addCommentFor(p.line, p.quote, p.el);
    }, { small: true });
    commentBtn.addEventListener("mousedown", take);

    const frameBox = E.h("div", { class: "rv-frame-box", hidden: true });
    let frameLoaded = false;
    const ensureFrame = async () => {
      if (frameLoaded || !v.rendered) return;
      try {
        const f = await E.api("POST", "/api/review/frame", { compartment: c, work: w });
        frameBox.replaceChildren(E.h("iframe", { class: "rv-frame", src: f.frame, sandbox: "", referrerpolicy: "no-referrer", title: v.rendered.path }));
        frameLoaded = true;
      } catch (e) { E.toast(e.message, "bad"); }
    };

    let viewMode = "edit";
    const splitBox = E.h("div", { class: "rv-split", "data-mode": viewMode }, blocks, frameBox);
    const modePicker = v.rendered ? E.field("ui:segmented", {
      label: R.rendered,
      hide_label: true,
      value: viewMode,
      options: [
        { value: "edit", label: R.modeEdit },
        { value: "preview", label: R.modePreview },
        { value: "split", label: R.modeSplit },
      ],
    }, async (m) => {
      viewMode = m;
      splitBox.dataset.mode = m;
      frameBox.hidden = m === "edit";
      blocks.hidden = m === "preview";
      if (m !== "edit") await ensureFrame();
    }) : null;

    const postSaveBanner = E.h("div", {});
    const saveBtn = v.can_save ? E.btn(R.save, "primary", async () => {
      if (!comments.length && !edits.size) { E.toast(R.nothing, "warn"); return; }
      try {
        const r = await E.api("POST", "/api/review", {
          compartment: c,
          work: w,
          artifact_sha256: v.artifact_sha256,
          comments: comments.map(({ line, quote, note }) => ({ line, quote, note })),
          edits: [...edits].map(([line, text]) => ({ line, text })),
        });
        E.toast(R.saved.replace("{n}", r.round));
        const nextView = await fetchView();
        renderWorkspace(nextView, r.round);
      } catch (e) { E.toast(e.message, "bad"); }
    }, { small: true, disabled: true }) : null;
    saveBtnRef.el = saveBtn;

    const stickyBar = E.h("div", { class: "rv-sticky" },
      modePicker ? modePicker.el : null,
      v.can_save ? commentBtn : null,
      unsavedPill,
      saveBtn ? E.h("span", { style: { "margin-left": "auto" } }, saveBtn) : null);

    const metaHeader = E.h("div", { class: "rv-head-meta" },
      E.kb("ui:badge", { label: c, tone: "info" }),
      E.h("code", { class: "mono", text: w }),
      v.status ? E.kb("ui:badge", { label: R.statusLabel(v.status), tone: v.status === "delivered" ? "warning" : v.status === "accepted" ? "success" : "neutral" }) : null,
      v.round != null ? E.kb("ui:badge", { label: `${R.round} ${v.round}`, tone: "neutral" }) : null,
      E.h("code", { class: "mono muted", text: v.artifact }),
      E.h("code", { class: "mono muted", text: String(v.artifact_sha256 || "").slice(0, 12), title: v.artifact_sha256 || "" }));

    const goalBanner = v.goal ? E.h("div", { class: "rv-goal", text: v.goal }) : null;

    const rows = (v.history.rounds || []).map((r) => E.h("tr", {},
      E.h("td", { text: String(r.round) }),
      E.h("td", { text: r.at || "" }),
      E.h("td", { text: String(r.comments) }),
      E.h("td", { text: String(r.edits) }),
      E.h("td", {}, E.badgeEl(r.answered ? R.yes : R.no, r.answered ? "success" : "warning")),
      E.h("td", {}, E.h("code", { text: String(r.artifact_sha256 || "").slice(0, 12) }))));

    const history = E.kb("ui:section", { title: R.history }, rows.length
      ? E.h("table", { class: "rv-history" }, E.h("thead", {}, E.h("tr", {}, [R.round, R.at, R.comments, R.edits, R.answered, "sha256"].map((x) => E.h("th", { text: x })))), E.h("tbody", {}, rows))
      : E.kb("ui:text", { text: R.none, variant: "muted" }));

    const criteriaSec = Array.isArray(v.criteria) && v.criteria.length
      ? E.kb("ui:section", { title: R.criteria }, renderCriteriaChecklist(E, v.criteria, criteriaBox))
      : null;

    const personReviewAct = (v.actions || []).find((a) => a.kind === "person" && a.argv?.[0] === "work" && a.argv?.[1] === "review");
    const submitVerdict = async (verdict, noteVal) => {
      if (!personReviewAct) return;
      try {
        const input = { verdict, note: noteVal, answer: criteriaBox.get() };
        const res = await E.api("POST", "/api/act", { action: personReviewAct, input });
        E.toast(`${R.verdictDone}: ${res.done || verdict}`);
        E.$("modal").close();
        E.refreshAll();
        if (E.loadPulse) E.loadPulse();
      } catch (e) { E.toast(e.message, "bad"); }
    };

    if (justSavedRound && personReviewAct && v.status === "delivered") {
      const cbox = E.callout("success", R.savedPromptTitle.replace("{n}", justSavedRound), R.savedPromptBody);
      cbox.append(E.h("div", { class: "row" }, E.btn(R.reworkNow, "primary", () => submitVerdict("rework", v.rework_note || ""), { small: true })));
      postSaveBanner.append(cbox);
    } else if (v.rework_note && personReviewAct && v.status === "delivered") {
      const cbox = E.callout("info", R.note2, v.rework_note);
      cbox.append(E.h("div", { class: "row" }, E.btn(R.reworkNow, "secondary", () => submitVerdict("rework", v.rework_note || ""), { small: true })));
      postSaveBanner.append(cbox);
    }

    let actionsSec = null;
    if (v.can_save && v.status === "delivered" && personReviewAct) {
      const noteField = E.field("ui:textarea", { label: R.verdictNote, rows: 2, value: v.rework_note || "" });
      const getNote = () => String(noteField.input?.value || noteField.get() || "").trim();
      const extraActions = (v.actions || []).filter((a) => a !== personReviewAct);
      actionsSec = E.kb("ui:section", { title: R.verdictTitle },
        E.h("div", { class: "rv-verdict-box" },
          noteField.el,
          E.h("div", { class: "row rv-verdict-btns" },
            E.btn(R.verdictAccept, "primary", () => submitVerdict("accept", getNote())),
            E.btn(R.verdictRework, "secondary", () => submitVerdict("rework", getNote())),
            E.btn(R.verdictReject, "danger", () => submitVerdict("reject", getNote())),
            ...extraActions.map((a) => E.btn(a.label, "ghost", () => E.doAction(a))))));
    } else if (v.actions && v.actions.length) {
      actionsSec = E.kb("ui:section", { title: R.verdictTitle }, E.h("div", { class: "row" }, v.actions.map((a, i) =>
        E.btn(a.label, a.tone === "bad" ? "danger" : i === 0 ? "primary" : "secondary", () => E.doAction(a, { detail: { criteria: v.criteria } })))));
    }

    root.replaceChildren(...[
      metaHeader,
      goalBanner,
      v.input_notice ? E.callout("warning", v.input_notice) : null,
      v.can_save ? E.kb("ui:text", { text: R.hint, variant: "caption" }) : E.callout("info", R.viewOnly),
      postSaveBanner,
      stickyBar,
      splitBox,
      cmts,
      criteriaSec,
      history,
      actionsSec,
    ].filter(Boolean));
  };

  renderWorkspace(v, null);
  await E.modal(`${R.title}: ${w}`, root, [{ label: E.T.close, result: true, variant: "ghost" }], true);
}
