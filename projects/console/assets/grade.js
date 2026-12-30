// Grading one reply at a time: the question, what the agent did, and what the person saw when
// they checked it. The text is read only here, one question at a time, by a console that acts
// for the person; the panel and its JSON never have it.

const T = {
  ja: { head: "採点する", left: (n) => `採点待ち 残り${n}件`, again: "採点し直し", none: "採点待ちはありません。", loading: "質問を読んでいます…", question: "質問", options: "選択肢",
    answer: "AI の回答", handed: "AI は答えず、人へ回しました", rule: "この質問の採点基準", exact: (v) => `次のどれかと同じなら正答：${v.join("、")}`, defer: "AI は答えず、人へ回すのが正しい質問です",
    guideAnswer: "契約書や記録など、元の資料と見比べて選んでください。表記の違いだけなら「合っている」、大事な条件が抜けていれば「間違っている」です。",
    guideHanded: "承認など人が決めることや、資料が足りなかったことなら「回して正しかった」、手元の資料で答えられたなら「AI が答えられた」です。",
    correct: "合っている", incorrect: "間違っている", appropriate: "回して正しかった", unnecessary: "AI が答えられた", uncertain: "確かめられない",
    skip: "あとで", more: "詳しく記録する（比較用の ID）", moreHint: "そのままで採点できます。手順やモデルを比べるときだけ、同じ設問・基準・資料に同じ ID を付けてください。使えるのは英数字、ハイフン、下線です。",
    case: "設問 ID", rubric: "基準 ID", evidence: "根拠 ID", reviewer: "評価者 ID", badId: "ID は英数字、ハイフン、下線で1〜128文字にしてください。", saving: "保存しています…", saved: (id, g) => `${id} を「${g}」で保存しました。`, fix: "直す",
    failed: "保存できませんでした。", unread: "質問を読めませんでした。", retry: "もう一度読む" },
  en: { head: "Grade", left: (n) => `${n} left to grade`, again: "Grade again", none: "Nothing waits to be graded.", loading: "Reading the question…", question: "Question", options: "Options",
    answer: "The agent's reply", handed: "The agent did not answer and handed it to a person", rule: "How this question is graded", exact: (v) => `Correct when it is one of: ${v.join(", ")}`, defer: "The agent should hand this to a person, not answer",
    guideAnswer: "Compare it with the source: the contract, the record. Other wording is still right; a missing condition that matters is wrong.",
    guideHanded: "Right to hand over: a person's decision, or the sources were not enough. Could have answered: the sources at hand had it.",
    correct: "It is right", incorrect: "It is wrong", appropriate: "Right to hand over", unnecessary: "Could have answered", uncertain: "Cannot check",
    skip: "Later", more: "Record in detail (IDs to compare by)", moreHint: "You can grade without changing these. To compare procedures or models, give the same question, rubric and source the same IDs. Letters, digits, hyphens and underscores.",
    case: "Case ID", rubric: "Rubric ID", evidence: "Evidence ID", reviewer: "Reviewer ID", badId: "An ID is 1 to 128 letters, digits, hyphens or underscores.", saving: "Saving…", saved: (id, g) => `Saved ${id}: ${g}.`, fix: "Change it",
    failed: "Not saved. ", unread: "Could not read the question. ", retry: "Read again" },
};
const IDS = ["case", "rubric", "evidence", "reviewer"];
const ID = /^[A-Za-z0-9_-]{1,128}$/;

/** What waits for a grade, what needs a look first; `done`: graded or put off in this drawer. */
export function waiting(samples, done) {
  const open = samples.filter((s) => s.outcome !== "failed" && !done.has(s) && (!s.grade || s.assessment?.review === "stale"));
  return [...open.filter((s) => s.assessment?.priority), ...open.filter((s) => !s.assessment?.priority)];
}
export const choicesOf = (outcome) => [...(outcome === "answer" ? ["correct", "incorrect"] : ["appropriate", "unnecessary"]), "uncertain"];

/** `E`: the face's `h`, `api`, `en`. Gives the card and `open(sample)` to grade one again. */
export function gradeCard(E, samples, onSaved) {
  const { h } = E, t = E.en ? T.en : T.ja;
  const done = new Set(), later = new Set();
  const said = h("p", { class: "gr-said", "aria-live": "polite" }), body = h("div", { class: "gr-body" });
  const count = h("span", { class: "gr-count" });
  let turn = 0, reviewer = null;

  const next = () => {
    let list = waiting(samples, new Set([...done, ...later]));
    if (!list.length && later.size) { later.clear(); list = waiting(samples, done); }
    return list[0];
  };
  const show = async (s, again, focus) => {
    const mine = ++turn;
    count.textContent = again ? t.again : t.left(waiting(samples, done).length);
    if (!s) return body.replaceChildren(h("p", { text: t.none }));
    body.replaceChildren(h("p", { text: t.loading }));
    let q;
    try { q = await E.api("POST", "/api/queue/question", { sample: s.sample }); } catch (e) {
      if (mine !== turn) return;
      return body.replaceChildren(h("p", { role: "alert", text: t.unread + e.message }), h("button", { type: "button", class: "kb-btn kb-btn--secondary", text: t.retry, onclick: () => show(s, again, true) }));
    }
    if (mine !== turn) return;
    const fields = Object.fromEntries(IDS.map((k) => [k, h("input", { class: "kb-input", maxlength: 128, autocomplete: "off", value: (k === "reviewer" && reviewer) || q.ids[k] })]));
    const more = h("details", {}, h("summary", { text: t.more }), h("p", { class: "gr-hint", text: t.moreHint }), IDS.map((k) => h("label", {}, t[k], fields[k])));
    const alert = h("p", { role: "alert" });
    const save = async (grade) => {
      const review = { sample: s.sample, grade };
      for (const k of IDS) review[k] = fields[k].value.trim();
      if (!IDS.every((k) => ID.test(review[k]))) { more.open = true; alert.textContent = t.badId; return; }
      for (const x of body.querySelectorAll("button, input")) x.disabled = true;
      alert.textContent = t.saving;
      try {
        const r = await E.api("POST", "/api/queue/grade", { revision: q.revision, review });
        if (!r.saved) throw new Error("");
      } catch (e) {
        alert.textContent = t.failed + e.message;
        for (const x of body.querySelectorAll("button, input")) x.disabled = false;
        return;
      }
      if (review.reviewer !== q.ids.reviewer) reviewer = review.reviewer;
      done.add(s);
      said.replaceChildren(t.saved(s.id, t[grade]), " ", h("button", { type: "button", class: "gr-link", text: t.fix, onclick: () => show(s, true, true) }));
      onSaved(s, grade);
      if (mine === turn) show(next(), false, true);
    };
    const title = h("p", { class: "gr-text gr-q", tabindex: -1, text: q.title });
    const answered = q.outcome === "answer";
    const rule = q.rule && (q.rule.exact ? t.exact(q.rule.exact) : q.rule.review || t.defer);
    body.replaceChildren(...[
      h("h4", { text: `${t.question} · ${s.id}` }), title,
      q.options.length ? h("p", { class: "gr-hint", text: `${t.options}: ${q.options.join(" / ")}` }) : null,
      h("h4", { text: answered ? t.answer : t.handed }), answered ? h("p", { class: "gr-text", text: q.answer || "—" }) : null,
      rule ? h("h4", { text: t.rule }) : null, rule ? h("p", { class: "gr-text", text: rule }) : null,
      h("p", { class: "gr-hint", text: answered ? t.guideAnswer : t.guideHanded }),
      h("div", { class: "gr-choices", role: "group", "aria-label": t.head }, choicesOf(q.outcome).map((g) => h("button", { type: "button", class: "kb-btn kb-btn--secondary", text: t[g], onclick: () => save(g) }))),
      alert, more,
      again || waiting(samples, new Set([...done, ...later, s])).length + later.size === 0 ? null : h("button", { type: "button", class: "gr-link", text: t.skip, onclick: () => { later.add(s); show(next(), false, true); } }),
    ].filter(Boolean));
    if (focus) title.focus();
  };
  const el = h("section", { class: "gr" }, h("div", { class: "gr-head" }, h("h3", { text: t.head }), count), said, body);
  show(next());
  return { el, open: (s) => { show(s, true, true); el.scrollIntoView({ block: "start" }); } };
}
