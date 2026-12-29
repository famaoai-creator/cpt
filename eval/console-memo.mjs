// Playwright smoke test with local assets and synthetic API responses only.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
const { chromium } = createRequire(import.meta.url)("playwright");
const assets = new URL("../projects/console/assets/", import.meta.url);
const browser = await chromium.launch({ channel: process.env.CHROME_CHANNEL || undefined });
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(6000);
  const errors = [], posts = [];
  page.on("pageerror", e => { errors.push(e); console.error(e); });
  const config = { locale: "ja", start: "today", theme: {}, look: { theme: "auto", font_scale: 1 },
    refresh: { seconds: 3600 }, keys: { q: "triage" },
    layout: { today: { columns: 1, panel: [{ use: "queue", span: 1, rows: 2 }] } } };
  function question(id) {
    const detail = { id, kind: "answer", from: "run:r1", compartment: "client" };
    const brief = { summary: "面談結果は？", from: detail.from, compartment: "client" };
    const action = { kind: "person", label: "回答を返す", argv: ["queue", "answer", id], brief,
      fields: [{ name: "word", kind: "textarea", label: "答え", required: true }] };
    return { id, key: id, category: "queue", cells: { title: brief.summary }, brief, detail, actions: [action] };
  }
  let rejectReply = false;
  const rows = [question("q1"), question("q2"), question("q3")];
  rows[2].detail.decides = { issue: "I-1" };
  rows[2].detail.person_only = true;
  let release;
  const pause = new Promise(resolve => { release = resolve; });
  await page.route("**/*", async route => {
    const u = new URL(route.request().url());
    if (u.origin !== "http://localhost") return route.abort();
    const path = u.pathname;
    if (!path.startsWith("/api/")) {
      const file = path === "/" ? "index.html" : path.slice(1).replace(/^ui\//, "kyberion-ui/");
      return route.fulfill({ path: fileURLToPath(new URL(file, assets)) });
    }
    if (path === "/api/act") {
      posts.push(route.request().postDataJSON());
      if (rejectReply) return route.fulfill({ status: 409, json: { error: "stale question" } });
      await pause;
      return route.fulfill({ json: { done: "answered" } });
    }
    const api = {
      "/api/console": { config, person: true, compartments: ["client"], panels: [], views: [], problems: [] },
      "/api/panel": { panel: { title: "Queue", badge: rows.length, view: { type: "table", columns: [], rows } } },
      "/api/triage": { person: true, items: rows },
      "/api/pulse": { waiting: rows.length }
    };
    return route.fulfill({ json: api[path] || {} });
  });
  await page.goto("http://localhost/#k=0123456789abcdef0123456789abcdef");
  const inputs = page.locator(".q-card textarea");
  const memo = inputs.first();
  await memo.fill("更新日 4月1日");
  await memo.press("Enter");
  await page.keyboard.insertText("条件 変更なし");
  const word = "更新日 4月1日\n条件 変更なし";
  assert.equal(await inputs.count(), 2);
  assert.equal(await memo.inputValue(), word);
  assert.equal(posts.length, 0);
  const refresh = async () => {
    const response = page.waitForResponse(r => r.url().includes("/api/panel?"));
    await page.locator("#btn-refresh").evaluate(b => b.click());
    await response;
    await page.waitForFunction(() => !document.querySelector(".panel-body.loading"));
  };
  await refresh();
  assert.equal(await memo.inputValue(), word, "panel refresh lost the reply");
  assert.equal(await memo.evaluate(x => x === document.activeElement), true);
  rows[1].detail.title = "変更後";
  rows[0].brief.why = "回答の自動化を保留";
  await refresh();
  assert.equal(await memo.inputValue(), word);
  assert.equal(await memo.evaluate(x => x === document.activeElement), true);
  rows[0].detail.compartment = "another";
  await refresh();
  assert.equal(await memo.inputValue(), "", "never restore across compartments");
  rows[0].detail.compartment = "client";
  await page.keyboard.press("Escape");
  await page.keyboard.press("q");
  const triage = page.locator("#modal textarea");
  await triage.fill("  ");
  await triage.press("Control+Enter");
  await triage.fill(word);
  await triage.dispatchEvent("keydown", { key: "Enter", ctrlKey: true, isComposing: true });
  assert.equal(posts.length, 0);
  await page.locator(".triage-nav button").last().click();
  assert.equal(await triage.inputValue(), "");
  await page.locator(".triage-nav button").first().click();
  assert.equal(await triage.inputValue(), word);
  await triage.press("Control+Enter");
  await triage.press("Control+Enter");
  await page.locator(".triage-nav button").last().click();
  await triage.fill("second");
  release();
  await page.waitForFunction(() => document.querySelector(".triage-progress")?.textContent.startsWith("1 / 2"));
  assert.equal(posts.length, 1);
  assert.deepEqual(posts[0].input, { word });
  assert.equal(posts[0].action.argv[2], "q1");
  assert.equal(await triage.count(), 1, "the next unanswered question should still be visible");
  assert.equal(await triage.inputValue(), "second");
  await page.keyboard.press("Escape");
  await page.locator("#modal").waitFor({ state: "hidden" });
  rejectReply = true;
  await memo.fill(word);
  await memo.press("Meta+Enter");
  await page.getByText("stale question", { exact: false }).first().waitFor();
  assert.equal(await memo.inputValue(), word);
  assert.equal(await memo.isEditable(), true);
  assert.equal(posts.length, 2);
  assert.deepEqual(errors, []);
  console.log("OK: multiline memo, decision separation, refresh, focus, one POST per reply, next question and failed reply recovery");
} finally {
  await browser.close();
}
