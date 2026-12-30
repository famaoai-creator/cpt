// A table read from its sums (`explore` of a cpt.panel/1 table): the sentence, the sum by day,
// the rows by size and by a column, each a part to press. Pressed parts narrow the rows
// together; the charts stay whole, so what is narrowed is still seen against the rest.

/** An amount to the cent, finer when it is less than one (text.rs writes the same). */
export const amount = (n) => (n > 0 && n < 0.01 ? n.toFixed(4) : n.toFixed(2));
export const money = (n, unit) => (unit === "USD" ? `$${amount(n)}` : unit ? `${amount(n)} ${unit}` : String(+n.toFixed(2)));

const BINS = 8, GROUPS = 6, FIRST = 10;
const DAY = 86400000;
const daysOf = ({ since, until }) => {
  const out = [];
  for (let t = Date.parse(since); t <= Date.parse(until) && out.length < 366; t += DAY) out.push(new Date(t).toISOString().slice(0, 10));
  return out;
};

/** The width of a size's bar: 1, 2 or 5 of a power of ten, so that the 95th in a hundred
    still has a bar of its own and only the few beyond share the last. */
export function step(sorted) {
  const at = (q) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] || 0;
  const want = (at(0.95) || at(1)) / (BINS - 1);
  if (!(want > 0)) return 1;
  const ten = 10 ** Math.floor(Math.log10(want));
  return +([1, 2, 5, 10].find((m) => m * ten >= want * (1 - 1e-9)) * ten).toPrecision(1);
}
const binOf = (v, w) => Math.min(BINS - 1, Math.floor(v / w + 1e-9));

/** Everything the view says, from the rows and what was pressed (`state`). `keep` is the
    text filter. No DOM: tests/explore.test.mjs checks that each part adds up to its rows. */
export function explore(v, state = {}, keep = (rows) => rows) {
  const x = v.explore, num = (r) => (typeof r.cells[x.measure] === "number" ? r.cells[x.measure] : null);
  const sum = (rows) => rows.reduce((n, r) => n + (num(r) ?? 0), 0);
  const name = (r, key) => (r.cells[key] == null ? "" : String(r.cells[key]));
  const by = (rows, of) => { const m = new Map(); for (const r of rows) { const k = of(r); if (m.has(k)) m.get(k).push(r); else m.set(k, [r]); } return m; };
  // `known`: whether any amount is. Rows with none are said to be unknown, not zero.
  const part = (rows, rest) => ({ rows: rows.length, sum: sum(rows), known: !rows.length || rows.some((r) => num(r) != null), ...rest });

  const perDay = x.days && by(v.rows, (r) => name(r, x.days.key));
  const days = x.days ? daysOf(x.days).map((d) => part(perDay.get(d) || [], { key: d })) : [];
  const known = v.rows.filter((r) => num(r) != null).sort((a, b) => num(a) - num(b));
  const w = step(known.map(num)), size = (r) => (num(r) == null ? null : binOf(num(r), w));
  const perSize = by(known, size), last = known.length ? size(known[known.length - 1]) : -1;
  const sizes = Array.from({ length: last + 1 }, (_, i) => part(perSize.get(i) || [], { key: i, from: i * w, to: i === BINS - 1 ? null : (i + 1) * w }));
  const middle = known.length ? (num(known[(known.length - 1) >> 1]) + num(known[known.length >> 1])) / 2 : null;

  const group = x.groups?.includes(state.group) ? state.group : x.groups?.[0];
  const total = sum(v.rows);
  const groups = group ? [...by(v.rows, (r) => name(r, group))].map(([key, rows]) => part(rows, { key })).sort((a, b) => b.sum - a.sum || b.rows - a.rows) : [];
  for (const g of groups) g.share = total > 0 ? g.sum / total : 0;

  // A size pressed before the bars changed their width no longer names one.
  const pressed = { day: state.day ?? null, size: state.size != null && state.width === w ? state.size : null, pick: state.group === group || state.group == null ? state.pick ?? null : null };
  const rows = keep(v.rows.filter((r) => (pressed.day == null || name(r, x.days.key) === pressed.day)
    && (pressed.size == null || size(r) === pressed.size) && (pressed.pick == null || name(r, group) === pressed.pick)));
  return { days, sizes, width: w, middle, most: known.length ? num(known[known.length - 1]) : null, group, groups, total, pressed, ...part(rows), rows };
}

const T = {
  ja: { perDay: (l) => `日ごとの${l}`, perRow: (l) => `1件ごとの${l}`, topDay: (d, m) => `いちばん多い日は${d}の${m}`, spread: (m, x) => `中央値 ${m}、最高 ${x}`,
    parts: "内訳", unknown: "不明", over: (m) => `${m}以上`, range: (a, b) => `${a}以上${b}未満`, none: "（なし）", n: (n) => `${n}件`, others: (n) => `ほか${n}種類`,
    all: "金額の高い順", some: "該当", drop: (l) => `「${l}」の条件を外す`, empty: "条件に合うものはありません。上の条件か絞り込みを外してください。", more: (n) => `残り${n}件を表示`, less: `${FIRST}件だけ表示` },
  en: { perDay: (l) => `${l} by day`, perRow: (l) => `${l} of each row`, topDay: (d, m) => `Most on ${d}: ${m}`, spread: (m, x) => `Median ${m}, highest ${x}`,
    parts: "By", unknown: "unknown", over: (m) => `${m} or more`, range: (a, b) => `${a} to under ${b}`, none: "(none)", n: (n) => `${n} rows`, others: (n) => `${n} others`,
    all: "Highest first", some: "Matching", drop: (l) => `Remove the condition "${l}"`, empty: "Nothing matches. Remove a condition above or the filter.", more: (n) => `Show ${n} more`, less: `Show only ${FIRST}` },
};

/** Draw it. `E`: the face's `h`, `en`, `keep` (the text filter) and `drawTable`. */
export function drawExplore(E, el, v, ctx) {
  const { h } = E, t = E.en ? T.en : T.ja, x = v.explore;
  const state = (ctx.explore = ctx.explore || {});
  const d = explore(v, state, E.keep);
  const say = (n) => money(n, x.unit), sumOf = (p) => (p.known ? say(p.sum) : t.unknown), short = (k) => k.slice(5).replace("-", "/");
  const label = (key) => v.columns.find((c) => c.key === key)?.label || key;
  const set = (change) => { Object.assign(state, change); ctx.rerender(); };
  const press = (key, value, more) => () => set({ [key]: d.pressed[key] === value ? null : value, all: false, ...more });
  const sizeName = (s) => (s.to == null ? t.over(say(s.from)) : t.range(say(s.from), say(s.to)));

  // One stop for the keyboard in each chart; the arrows go along its bars.
  const bars = (kind, title, note, parts) => {
    const peak = Math.max(...parts.map((p) => p.high), 0), first = Math.max(0, parts.findIndex((p) => p.on));
    const row = h("div", { class: "xp-bars", role: "group", "aria-label": title }, parts.map((p, i) => h("button", {
      type: "button", class: "xp-bar", "data-part": `${kind}:${p.key}`, "aria-pressed": String(p.on), "aria-label": p.say, title: p.say, tabindex: i === first ? 0 : -1, onclick: p.press,
    }, h("span", { class: "xp-col" }, p.top ? h("span", { class: "xp-n", text: p.top }) : null, h("i", { style: { height: p.high > 0 ? `${Math.max(2, 100 * p.high / peak).toFixed(1)}%` : "0" } })),
    h("span", { class: "xp-tick", text: p.tick }))));
    row.addEventListener("keydown", (e) => {
      const to = { ArrowRight: 1, ArrowLeft: -1 }[e.key], all = [...row.children], at = all.indexOf(document.activeElement);
      const next = to && all[at + to];
      if (!next) return;
      e.preventDefault(); e.stopPropagation();
      all[at].tabIndex = -1; next.tabIndex = 0; next.focus();
    });
    if (parts.some((p) => p.on)) row.dataset.picked = "1";
    return h("section", { class: "xp-chart" }, h("h3", { text: title }), h("p", { class: "xp-note", text: note }), row);
  };

  const charts = [];
  if (d.days.length) {
    const top = d.days.reduce((a, b) => (b.sum > a.sum ? b : a)), every = Math.ceil(d.days.length / 5);
    charts.push(bars("day", t.perDay(label(x.measure)), t.topDay(short(top.key), say(top.sum)), d.days.map((p, i) => ({
      key: p.key, high: p.sum, on: d.pressed.day === p.key, tick: i % every === 0 ? short(p.key) : "", say: `${short(p.key)} ${sumOf(p)} ${t.n(p.rows)}`, press: press("day", p.key) }))));
  }
  if (d.sizes.length) charts.push(bars("size", t.perRow(label(x.measure)), t.spread(say(d.middle), say(d.most)), d.sizes.map((p) => ({
    key: p.key, high: p.rows, on: d.pressed.size === p.key, top: p.rows ? String(p.rows) : "", tick: `${x.unit === "USD" ? "$" : ""}${+p.from.toPrecision(3)}${p.to == null ? "+" : ""}`,
    say: `${sizeName(p)} ${t.n(p.rows)}`, press: press("size", p.key, { width: d.width }) }))));

  const peak = Math.max(...d.groups.map((g) => g.sum), 0), rest = d.groups.slice(GROUPS);
  const line = (g, name) => [h("span", { class: "xp-name", text: name, title: name }), h("span", { class: "xp-track" }, h("i", { style: { width: `${peak > 0 ? (100 * g.sum / peak).toFixed(1) : 0}%` } })),
    h("span", { text: sumOf(g) }), h("span", { class: "xp-dim", text: g.known ? `${Math.round(100 * g.share)}%` : "—" }), h("span", { class: "xp-dim", text: t.n(g.rows) })];
  const total = (k) => rest.reduce((n, g) => n + g[k], 0);
  const groups = d.group && h("section", {},
    h("div", { class: "xp-head" }, h("h3", { text: t.parts }), h("div", { class: "xp-seg", role: "group", "aria-label": t.parts }, x.groups.map((k) => h("button", {
      type: "button", "data-part": `group:${k}`, "aria-pressed": String(k === d.group), text: label(k), onclick: () => set({ group: k, pick: null, all: false }) })))),
    d.groups.slice(0, GROUPS).map((g) => h("button", { type: "button", class: "xp-line", "data-part": `pick:${g.key}`, "aria-pressed": String(d.pressed.pick === g.key),
      onclick: press("pick", g.key, { group: d.group }) }, line(g, g.key || t.none))),
    rest.length ? h("div", { class: "xp-line" }, line({ sum: total("sum"), share: total("share"), rows: total("rows"), known: rest.some((g) => g.known) }, t.others(rest.length))) : null);

  const on = [["day", d.pressed.day && short(d.pressed.day)], ["size", d.pressed.size != null && sizeName(d.sizes[d.pressed.size])], ["pick", d.pressed.pick != null && (d.pressed.pick || t.none)]].filter(([, l]) => l);
  const list = h("section", {}, h("div", { class: "xp-head" },
    h("h3", { "aria-live": "polite", text: `${on.length || ctx.query ? t.some : t.all} · ${t.n(d.rows.length)} · ${sumOf(d)}` }),
    on.map(([k, l]) => h("button", { type: "button", class: "xp-chip", "data-part": `${k}:${d.pressed[k]}`, "aria-label": t.drop(l), onclick: () => set({ [k]: null, all: false }) }, `${l} ×`))));
  if (d.rows.length) E.drawTable(list, { ...v, rows: d.rows }, ctx, state.all ? Infinity : FIRST);
  else list.append(h("p", { class: "xp-note", text: t.empty }));
  if (d.rows.length > FIRST) list.append(h("button", { type: "button", class: "xp-more", "data-part": "more", text: state.all ? t.less : t.more(d.rows.length - FIRST), onclick: () => set({ all: !state.all }) }));

  el.append(h("div", { class: "xp" }, h("div", {}, h("p", { class: "xp-lead", text: x.lead }), x.note ? h("p", { class: "xp-note", text: x.note }) : null),
    h("div", { class: "xp-charts" }, charts), groups, list));
}
