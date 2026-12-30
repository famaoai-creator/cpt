import test from "node:test";
import assert from "node:assert/strict";
import { inputFlow } from "../assets/settings.js";

test("the operator sees the receiver, manual role and review path without capturing", () => {
  const node = (type, props, ...children) => ({ type, props, children });
  const E = { S: { desc: { config: { locale: "ja" } } }, h: node, kb: node, btn: node };
  const flow = { personal: ["mine"], focus: "team", stage: "inspect", truncated: true,
    sources: [{ from: "mine/mic", compartment: "team", source: "voice", recipes: ["notes", "task"], manual_recipes: ["notes"] }] };
  const page = JSON.stringify(inputFlow(E, flow, assert.fail));
  assert.match(page, /mine\/mic → team\/voice → notes（手動）, task/);
  assert.match(page, /先頭64件/);
  assert.match(page, /--role <role>/);
  assert.match(page, /cpt work review --compartment team/);
  E.S.desc.config.locale = "en";
  assert.match(JSON.stringify(inputFlow(E, flow, assert.fail)), /notes \(manual\), task/);
});

test("the focus distinguishes declarations from missing or expired receivers and can be refreshed", () => {
  const node = (type, props, ...children) => ({ type, props, children });
  let refresh;
  const E = { S: { compartment: "project" }, h: node, kb: node, btn: (label, _, click) => {
    if (label === "経路を再確認") refresh = click;
    return label;
  } };
  const mic = { device: "microphone", compartment: "mine", source: "mic", uses_focus: true,
    recipes: ["task"], manual_recipes: [], recipes_truncated: true, focus_receiver: null };
  const flow = { personal: ["mine"], stage: "inspect", focus: "project", focus_until: 4102444800, sources: [mic] };
  let refreshed = 0;
  const render = () => JSON.stringify(inputFlow(E, flow, assert.fail, () => refreshed++));
  assert.match(render(), /受け取り設定なし　project/);
  refresh();
  assert.equal(refreshed, 1);
  mic.focus_receiver = "voice";
  const page = render();
  assert.match(page, /受け取り設定あり　project\/voice/);
  assert.match(page, /最大16件/);
  assert.match(page, /cpt work review --compartment project/);
  assert.doesNotMatch(page, /cpt intake status\\ncpt device capture/);
  flow.focus_until = 1;
  assert.doesNotMatch(render(), /受け取り設定あり/);
  for (const stage of ["conflict", "inactive-personal", "review-personal"]) {
    flow.stage = stage;
    assert.doesNotMatch(render(), /cpt device capture/);
  }
});
