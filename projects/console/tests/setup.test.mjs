import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fillEntry, followScopes, formRoles, missing, scopedChoices, setupSteps } from "../assets/setup.js";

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
});
