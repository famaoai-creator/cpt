// cpt console: how setting something goes, the same for every form: install it, accept it,
// fill it in, accept what was saved. Only decisions from the form and cpt's answers are here
// (no page, no program's name); settings.js draws them.

const live = (table) => Object.keys(table || {}).filter((n) => table[n] !== null);
const isEmpty = (v) => v == null || (typeof v === "string" && !v.trim()) || (Array.isArray(v) && !v.length);

// The tables of a form that have one entry per compartment.
export const compartmentTables = (schema) => Object.entries(schema?.properties || {})
  .filter(([, s]) => s.additionalProperties && s["x-entry-choices-from"] === "compartments").map(([k]) => k);

// The compartments with an entry: `[cpt] scopes`, where an extension may keep state, has to
// name each of them.
export const usedCompartments = (schema, values) => [...new Set(compartmentTables(schema).flatMap((k) => live(values[k])))];
const scopesField = (schema) => {
  const s = schema?.properties?.cpt?.properties?.scopes;
  return s?.type === "array" && s["x-choices-from"] === "compartments" ? s : null;
};

// Name an entry's compartment among the scopes; `added` keeps what the page itself put there,
// so removing the entry takes back only that and never a scope the person had.
export function followScopes(schema, values, added) {
  if (!scopesField(schema)) return;
  const used = usedCompartments(schema, values);
  const now = values.cpt?.scopes || [];
  const kept = now.filter((c) => used.includes(c) || !added.has(c));
  for (const c of [...added]) if (!used.includes(c)) added.delete(c);
  for (const c of used) if (!kept.includes(c)) { kept.push(c); added.add(c); }
  if (kept.length !== now.length || kept.some((c, i) => c !== now[i])) values.cpt = { ...(values.cpt || {}), scopes: kept };
}

// The choices of a field inside one compartment's entry. A role the form means for another
// single field (a coordinator) is not offered here.
export function scopedChoices(options, compartment, field, source, roles = []) {
  const elsewhere = source === "roles" ? new Set(roles.filter((r) => r.single && r.field && r.field !== field).map((r) => r.name)) : new Set();
  return (options || []).filter((o) => !(o && typeof o === "object" && o.compartment && compartment && o.compartment !== compartment)
    && !elsewhere.has(String(o && typeof o === "object" ? o.value : o)));
}

// The form's roles, each with whether its field takes one role or several.
export function formRoles(form) {
  const entries = compartmentTables(form.schema).map((k) => form.schema.properties[k].additionalProperties.properties || {});
  return (form.roles || []).map((r) => ({ ...r, single: entries.some((e) => e[r.field]?.type === "string") }));
}

// Fill what has only one answer: a required field with one choice, and the roles the form
// names for a field. What the person already set is never changed.
export function fillEntry(schema, entry, compartment, choices, roles, present) {
  const put = (k, s, names) => { entry[k] = s.type === "array" ? names : names[0]; };
  for (const [k, s] of Object.entries(schema.properties || {})) {
    if (!isEmpty(entry[k])) continue;
    const named = roles.filter((r) => r.field === k && present.includes(r.name)).map((r) => r.name);
    if (named.length) { if (s.default !== named[0]) put(k, s, named); continue; }
    if (!(schema.required || []).includes(k) || !s["x-choices-from"]) continue;
    const only = scopedChoices(choices[s["x-choices-from"]], compartment, k, s["x-choices-from"], roles);
    if (only.length === 1) put(k, s, [String(only[0]?.value ?? only[0])]);
  }
}

// The required fields with nothing in them, as the titles that lead to each.
export function missing(schema, values, title, at = []) {
  const out = [];
  for (const [k, s] of Object.entries(schema.properties || {})) {
    const here = [...at, title(s, k)];
    const v = values?.[k];
    if (s.type === "object" && s.additionalProperties) {
      for (const n of live(v)) out.push(...missing(s.additionalProperties, v[n], title, [...here, n]));
    } else if (s.type === "object") {
      // A table left empty is not written, so nothing in it is asked for.
      if (v && Object.values(v).some((x) => !isEmpty(x))) out.push(...missing(s, v, title, here));
      else if ((schema.required || []).includes(k)) out.push(here);
    } else if ((schema.required || []).includes(k) && isEmpty(v)) out.push(here);
  }
  return out;
}

// Where a form stands. `pending` are the operator's files waiting for accept; `outdated`: the
// form that is in is not the one its project now gives (settings already made stay in effect).
export function setupSteps({ installed, set, draft, file, pending, outdated = false }) {
  const done = {
    install: installed && (set || !outdated),
    allow: installed && (set || !outdated) && !pending.includes("ext/console.toml"),
    fill: installed && set && !draft,
    accept: installed && set && !draft && !pending.includes(file),
  };
  // What the person sets here is in effect with the save; accepting is a step only while
  // something of it does wait.
  const waits = { allow: installed && !done.allow && pending.includes("ext/console.toml"), accept: done.fill && !done.accept };
  const ids = ["install", "allow", "fill", "accept"].filter((id) => waits[id] !== false);
  const now = ids.find((id) => !done[id]) || null;
  return ids.map((id) => ({ id, done: done[id], now: id === now }));
}

// Compartments given a place to keep state while the table that says what to do in each is
// empty: the program has nothing to start with. `others`: the file has keys the form does not
// name (an older way to write it), so an empty table says nothing.
export function entryless(schema, values, others) {
  const scopes = scopesField(schema) ? values?.cpt?.scopes || [] : [];
  const tables = compartmentTables(schema);
  return !others && scopes.length && tables.length && !usedCompartments(schema, values || {}).length ? { table: tables[0], compartments: scopes } : null;
}

export const isSet = (f) => !!f.sha256 && Object.keys(f.values || {}).length > 0 && !entryless(f.form.schema, f.values, f.others);
// The settings with an entry for each of `chosen`, filled with what has one answer, taking the
// roles the form names as there (setting it up adds them). Null when a person has to decide
// more than which compartments. A scope without any entry was never in use and is dropped.
export function quickValues(form, settings, chosen, choices) {
  const tables = compartmentTables(form.schema);
  if (tables.length !== 1 || !form.roles?.length || settings?.error || settings?.others) return null;
  const values = JSON.parse(JSON.stringify(settings?.values || {}));
  const s = form.schema.properties[tables[0]];
  if (entryless(form.schema, values, false)) values.cpt = { ...values.cpt, scopes: [] };
  const table = (values[tables[0]] ||= {});
  const roles = formRoles(form);
  for (const c of chosen) {
    table[c] ||= {};
    fillEntry(s.additionalProperties, table[c], c, { ...choices, roles: [] }, roles, roles.map((r) => r.name));
  }
  followScopes(form.schema, values, new Set());
  return missing(form.schema, values, (_s, k) => k).length ? null : values;
}

export const programOf = (p) => String(p.program || p.command?.[0] || "").split(/[\\/]/).pop().replace(/\.exe$/i, "");

// The settings that were begun and are not in effect: a form that is in, or one whose program
// (`cpt-<project>`) already gives a registered panel. Each with the step that is next. What
// only waits for accept is left out: the page says that at the top already.
export function unfinished({ forms, available, panels, pending, drafts = [] }) {
  const given = new Map((available || []).filter((a) => !a.error).map((a) => [a.settings_file, a]));
  // A file that could not be read (a page that only shows) says nothing about where it stands.
  const unread = new Set((forms || []).filter((f) => f.error).map((f) => f.form.file));
  const out = (forms || []).filter((f) => !f.error).map((f) => ({ file: f.form.file, title: f.form.title, installed: true,
    steps: setupSteps({ installed: true, set: isSet(f), draft: drafts.includes(f.name), file: f.form.file, pending, outdated: given.get(f.form.file)?.state === "update-available" }) }));
  const programs = new Set((panels || []).filter((p) => p.state !== "missing").map(programOf));
  for (const [file, a] of given) {
    if (unread.has(file) || out.some((x) => x.file === file) || !programs.has(`cpt-${a.project}`)) continue;
    out.push({ file, title: a.title || a.project, steps: setupSteps({ installed: false, file, pending }) });
  }
  return out.map(({ steps, ...x }) => ({ ...x, step: steps.find((s) => s.now)?.id, left: steps.filter((s) => !s.done).length }))
    .filter((x) => x.step === "install" || x.step === "fill");
}
