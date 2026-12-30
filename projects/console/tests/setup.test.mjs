import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { entryless, fillEntry, followScopes, formRoles, isSet, missing, quickValues, scopedChoices, setupSteps, unfinished } from "../assets/setup.js";

const formOf = (project) => JSON.parse(readFileSync(new URL(`../../${project}/console.form.json`, import.meta.url))).form;
const choices = {
  "compartment-folders": [{ value: "/t/a", compartment: "a" }, { value: "/t/b", compartment: "b" }],
  roles: [{ value: "coordinator", compartment: "a" }, { value: "writer", compartment: "a" }, { value: "other", compartment: "b" }],
};
const title = (_s, k) => k;

test("choosing a compartment once fills its scope, folder and the roles its label has", () => {
  const form = formOf("desk");
  const roles = formRoles(form);
  const values = { desks: { a: {} } };
  const added = new Set();
  followScopes(form.schema, values, added);
  fillEntry(form.schema.properties.desks.additionalProperties, values.desks.a, "a", choices, roles, ["coordinator", "writer"]);
  assert.deepEqual(values, { desks: { a: { folder: "/t/a", roles: ["writer"] } }, cpt: { scopes: ["a"] } });
  assert.deepEqual(missing(form.schema, values, title), []);
});

test("another project's form fills the same way without roles or scopes", () => {
  const form = formOf("playground");
  const values = { compartments: { b: {} } };
  followScopes(form.schema, values, new Set());
  fillEntry(form.schema.properties.compartments.additionalProperties, values.compartments.b, "b", choices, formRoles(form), []);
  assert.deepEqual(values, { compartments: { b: { folder: "/t/b" } } });
});

test("what the person set stays, and roles the label lacks are not named", () => {
  const form = formOf("desk");
  const entry = { folder: "/elsewhere" };
  fillEntry(form.schema.properties.desks.additionalProperties, entry, "b", { ...choices, roles: [] }, formRoles(form), []);
  assert.deepEqual(entry, { folder: "/elsewhere" });
  assert.deepEqual(missing(form.schema, { desks: { b: entry, gone: null } }, title), [["desks", "b", "roles"]]);
});

test("removing an entry takes back only the scope the page added", () => {
  const { schema } = formOf("desk");
  const added = new Set();
  const values = { desks: { a: {}, b: {} }, cpt: { scopes: ["a"] } };
  followScopes(schema, values, added);
  assert.deepEqual(values.cpt.scopes, ["a", "b"]);
  values.desks = { a: null, b: null };
  followScopes(schema, values, added);
  assert.deepEqual(values.cpt.scopes, ["a"]);
});

test("a coordinator is not offered where threads' or improvement roles are chosen", () => {
  const roles = formRoles(formOf("desk"));
  const names = (field) => scopedChoices(choices.roles, "a", field, "roles", roles).map((o) => o.value);
  assert.deepEqual(names("roles"), ["writer"]);
  assert.deepEqual(names("role"), ["writer"]);
});

test("the steps say what is next, and a draft is not done", () => {
  const now = (x) => setupSteps({ installed: true, set: false, draft: false, file: "ext/x.toml", pending: [], ...x }).find((s) => s.now)?.id;
  assert.equal(now({ installed: false }), "install");
  assert.equal(now({ pending: ["ext/console.toml"] }), "allow");
  assert.equal(now({}), "fill");
  assert.equal(now({ set: true, draft: true }), "fill");
  assert.equal(now({ set: true, pending: ["ext/x.toml"] }), "accept");
  assert.equal(now({ set: true, pending: ["connections.toml"] }), undefined);
  // Accepting is a step only while something of the form waits.
  const ids = (x) => setupSteps({ installed: true, set: true, draft: false, file: "ext/x.toml", pending: [], ...x }).map((s) => s.id);
  assert.deepEqual(ids({}), ["install", "fill"]);
  assert.deepEqual(ids({ pending: ["ext/console.toml", "ext/x.toml"] }), ["install", "allow", "fill", "accept"]);
});

test("what was begun and is not in effect is named with its next step, whichever project it is", () => {
  const form = (file) => ({ name: `project-${file}`, form: { file, title: file }, values: {}, sha256: "" });
  const given = (project, state) => ({ project, settings_file: `ext/${project}.toml`, title: project, state });
  const of = (x) => unfinished({ pending: [], ...x }).map(({ file, step, left }) => [file, step, left]);
  // An old form that was never filled in is updated first; one in effect is left alone.
  const old = { forms: [form("ext/a.toml")], available: [given("a", "update-available")] };
  assert.deepEqual(of(old), [["ext/a.toml", "install", 2]]);
  assert.deepEqual(of({ ...old, forms: [{ ...form("ext/a.toml"), values: { x: 1 }, sha256: "s" }] }), []);
  assert.deepEqual(of({ forms: [form("ext/a.toml")], available: [given("a", "current")] }), [["ext/a.toml", "fill", 1]]);
  // A registered panel of a project whose form is not in; a project nobody began is not named.
  const panels = [{ state: "active", command: ["/bin/cpt-b", "panel"] }, { state: "missing", program: "/bin/cpt-c" }];
  assert.deepEqual(of({ available: [given("b", "not-installed"), given("c", "not-installed")], panels }), [["ext/b.toml", "install", 2]]);
  // A page that only shows cannot read the settings: nothing is said of them.
  const unread = { ...form("ext/b.toml"), values: null, sha256: null, error: "the person's" };
  assert.deepEqual(of({ forms: [unread], available: [given("b", "update-available")], panels }), []);
  // Waiting for accept is said by the approval bar, not twice.
  assert.deepEqual(of({ ...old, available: [], pending: ["ext/console.toml"] }), []);
});

test("scopes without one entry are not settings in effect, unless the file is written another way", () => {
  const form = formOf("desk");
  const f = (values, others = false) => ({ name: "d", form: { ...form, file: "ext/desk.toml" }, values, sha256: "s", others });
  const bare = { cpt: { scopes: ["a", "b"] } };
  assert.deepEqual(entryless(form.schema, bare, false), { table: "desks", compartments: ["a", "b"] });
  assert.equal(isSet(f(bare)), false);
  assert.equal(isSet(f({ ...bare, desks: { a: null } })), false);
  assert.equal(isSet(f(bare, true)), true);
  assert.equal(isSet(f({ ...bare, desks: { a: {} } })), true);
  assert.equal(unfinished({ forms: [f(bare)], pending: [] })[0].step, "fill");
  const media = formOf("playground");
  assert.equal(isSet({ form: media, values: { folder: "/x" }, sha256: "s" }), true);
});

test("choosing compartments is enough for the whole settings, and only when it really is", () => {
  const form = formOf("desk");
  const bare = { values: { cpt: { scopes: ["a", "b"] } } };
  // Only the chosen one is written: a scope that never had an entry goes with the others.
  assert.deepEqual(quickValues(form, bare, ["a"], choices), { cpt: { scopes: ["a"] }, desks: { a: { folder: "/t/a", roles: ["writer"] } } });
  const mine = { values: { desks: { b: { folder: "/t/b", roles: ["mine"] } }, cpt: { scopes: ["b"] } } };
  assert.deepEqual(quickValues(form, mine, ["a"], choices).desks.b, { folder: "/t/b", roles: ["mine"] });
  assert.deepEqual(quickValues(form, mine, ["a"], choices).cpt.scopes, ["b", "a"]);
  // No folder to choose, a file written another way or not read, a form that needs more.
  assert.equal(quickValues(form, bare, ["c"], choices), null);
  assert.equal(quickValues(form, { ...bare, others: true }, ["a"], choices), null);
  assert.equal(quickValues(form, { error: "x" }, ["a"], choices), null);
  assert.equal(quickValues(formOf("playground"), {}, ["a"], choices), null);
});
