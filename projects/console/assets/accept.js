// cpt console: what a change of the operator's files allows, item by item, where the person is
// asked to accept it. Every "Accept" of the page comes here (doAction), so none shows only
// file names. The words are the server's (GET /api/operator/changes); what is accepted is what
// was shown (its fingerprint goes back with the accept).

const W = {
  ja: {
    title: "この変更を許可しますか？", lead: "許可すると、次の項目がすべて有効になります。止まっていた自動の処理も動きます。", accept: "この内容を許可する",
    added: "新しい", changed: "変更", removed: "削除", program: (sha) => `プログラムなどのファイルです。中身は項目では示せません（指紋 ${sha}）`, gone: "このファイルはなくなりました",
    whole: "前に承認した内容の控えがないため、違いだけを示せません。いまの内容をすべて出しています。", more: (n) => `ほかに ${n} 項目あります`, look: "注意", raw: "ファイルの全文", nothing: "承認を待っている変更はありません", counts: (n) => `${n} 項目`,
  },
  en: {
    title: "Allow these changes?", lead: "Everything below takes effect when you allow it. What had stopped runs again.", accept: "Allow what is shown",
    added: "new", changed: "changed", removed: "removed", program: (sha) => `A program or another file: its content has no items to show (fingerprint ${sha})`, gone: "This file is gone",
    whole: "No copy of what you accepted before was kept, so the difference cannot be told: this is all that is there now.", more: (n) => `${n} more items`, look: "Look", raw: "The whole file", nothing: "No change waits for your accept", counts: (n) => `${n} items`,
  },
};

/// Items in words (`{mark, text, details, warn}`, or a plain text) as a list.
export function itemList(E, items) {
  const L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  return E.h("ul", { class: "change-items" }, (items || []).map((x) => (typeof x === "string" ? E.h("li", { text: x })
    : E.h("li", { "data-mark": x.mark, "data-warn": x.warn ? "1" : undefined },
      E.h("strong", { text: `${{ "+": "＋", "-": "−", "~": "→" }[x.mark] || ""} ${x.text}` }), x.warn ? E.h("span", { class: "chip", "data-tone": "warn", text: L.look }) : null,
      x.details?.length ? E.h("ul", {}, x.details.map((d) => E.h("li", { text: d }))) : null))));
}

function fileBlock(E, L, f) {
  const n = f.items?.length || 0;
  const warn = (f.items || []).some((x) => x.warn);
  const raw = E.h("div", {});
  const showRaw = E.btn(L.raw, "ghost", async () => {
    try {
      const v = await E.api("GET", `/api/operator/file?file=${encodeURIComponent(f.file)}`);
      raw.replaceChildren(E.kb("ui:code", { code: v.text, title: f.file }));
    } catch (e) { E.toast(e.message, "bad"); }
  }, { small: true });
  // A long list (a kit's own files) waits folded; what deserves a look never does.
  return E.h("details", { class: "change-file", open: n > 0 && (n <= 12 || warn) ? true : undefined },
    E.h("summary", {}, E.h("strong", { text: f.title }), f.title === f.file ? null : E.h("span", { class: "muted", text: f.file }),
      E.h("span", { class: "chip", "data-tone": f.change === "removed" ? "warn" : "info", text: L[f.change] || f.change }), n ? E.h("span", { class: "muted", text: L.counts(n) }) : null),
    f.items && !f.compared && f.change === "changed" ? E.h("p", { class: "muted", text: L.whole }) : null,
    f.items ? itemList(E, f.items) : E.h("p", { class: "muted", text: f.change === "removed" ? L.gone : L.program(String(f.sha256 || "").slice(0, 12)) }),
    f.more ? E.h("p", { class: "muted", text: L.more(f.more) }) : null,
    f.change !== "removed" ? showRaw : null, raw);
}

/// Show what waits and ask; `note`: why it did not take effect with the save. The action to run (accepting exactly what was shown), or null.
export async function askAccept(E, note) {
  const L = W[E.S.desc?.config.locale === "en" ? "en" : "ja"];
  let v;
  try { v = await E.api("GET", "/api/operator/changes"); } catch (e) { E.toast(e.message, "bad"); return null; }
  if (v.accepted) { E.toast(L.nothing); return null; }
  // What deserves a look first, then settings, then the files that have no items.
  const rank = (f) => ((f.items || []).some((x) => x.warn) || f.guards ? 0 : f.items ? 1 : 2);
  const files = [...v.files].sort((a, b) => rank(a) - rank(b));
  const body = E.h("div", { class: "changes" }, note ? E.callout("warning", note) : null, E.callout("info", L.lead), files.map((f) => fileBlock(E, L, f)));
  const ok = await E.modalStack(L.title, body, () => true, { label: L.accept, variant: "primary" });
  return ok ? { kind: "person", label: L.accept, argv: ["ext", "accept", "--shown", v.fingerprint], fields: [] } : null;
}
