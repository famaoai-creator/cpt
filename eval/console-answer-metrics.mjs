// Synthetic panel and real Console assets. No model, server, or external requests.
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
const { chromium } = createRequire(import.meta.url)("playwright");
const assets = new URL("../projects/console/assets/", import.meta.url);
const browser = await chromium.launch({channel:process.env.CHROME_CHANNEL || undefined});
try {
  const page = await browser.newPage({viewport:{width:1100,height:760}});
  page.setDefaultTimeout(5000);
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  await page.addInitScript(() => Object.defineProperty(navigator, "clipboard", {
    value: { writeText: async text => { window.copied = JSON.parse(text); } }
  }));
  const config = { locale:"ja", start:"today", theme:{}, look:{theme:"auto",font_scale:1},
    refresh:{seconds:3600}, keys:{}, layout:{today:{columns:1,panel:[{use:"answer_metrics",span:1,rows:2}]}} };
  const samples = Array.from({ length: 500 }, (_, i) => ({
    id:"q"+i, case:i===12 ? "special-case" : null, grade:i===12 ? "correct" : null,
    outcome:i===0 ? "failed" : "answer", roles:["reader"], models:["test"], cost:null, sample:"a".repeat(64)
  }));
  Object.assign(samples[9], {grade:"correct",assessment:{source:"program",review:"sample",priority:true,check_case:"auto"}});
  samples[10].assessment = {proposed_by:"agent", proposed:"uncertain", priority:true, review:"verify"};
  samples[10].assessment.review_role = "judge";
  samples[11].assessment = {review:"stale", priority:true, check_case:"renewal", check_rubric:"v2"};
  Object.assign(samples[13], {grade:"uncertain", case:"hold", rubric:"v1", assessment:{source:"manual", review:"verify", priority:true}});
  Object.assign(samples[499], {review_linked:true, cost:0.02, combined_cost:0.05, assessment:{revision:"b".repeat(64)}});
  let saves = 0, sent, person = true;
  const asked = [];
  samples[1].assessment = {revision:"c".repeat(64)};
  const rows = ["100.0% (1/1)", "9.0% (9/100)", null].map((accuracy,i)=>({
    compartment:"c"+i, key:"c"+i, cells:{compartment:"c"+i,accuracy}, detail:{samples,currency:"USD",review_agreement:{agent:{agreed:1,compared:2,false_pass:1}}}
  }));
  const panel = {title:"回答の品質と費用", view:{type:"table",columns:[
    {key:"compartment",kind:"text",label:"区画"}, {key:"accuracy",kind:"text",label:"正答率"}
  ],rows}};
  await page.route("**/*", async route => {
    const u = new URL(route.request().url());
    if (u.origin !== "http://localhost") return route.abort();
    if (!u.pathname.startsWith("/api/")) {
      const file = u.pathname === "/" ? "index.html" : u.pathname.slice(1).replace(/^ui\//, "kyberion-ui/");
      return route.fulfill({path:fileURLToPath(new URL(file,assets))});
    }
    if (u.pathname === "/api/queue/question") {
      asked.push(route.request().postDataJSON().sample);
      return route.fulfill({json:{title:"更新日はいつか",options:[],outcome:"answer",answer:"2027年4月1日",rule:{exact:["2027-04-01"]},
        ids:{case:"auto-1",rubric:"operator-check-v1",evidence:"auto-2",reviewer:"operator"},revision:"b".repeat(64)}});
    }
    if (u.pathname === "/api/queue/grade") {
      sent = route.request().postDataJSON();
      if (++saves === 1) return route.fulfill({status:409,json:{error:"stale"}});
      return route.fulfill({json:{saved:true}});
    }
    const api = {
      "/api/console":{config, person, compartments:["c0","c1","c2"],panels:[],views:[],problems:[]},
      "/api/panel":{panel}, "/api/pulse":{waiting:0}
    };
    return route.fulfill({json:api[u.pathname] || {}});
  });
  const open = async () => {
    await page.goto("about:blank");
    await page.goto("http://localhost/#k=0123456789abcdef0123456789abcdef");
    await page.getByText("正答率", {exact:true}).first().click();
    const first = page.locator("tbody tr").first();
    assert.match(await first.innerText(), /9\.0%/);
    await first.press("Enter");
    assert.equal(await page.locator("#drawer").getAttribute("aria-hidden"), "false");
  };
  const drawer = page.locator("#drawer-body");

  // A console that acts for the person: what needs a look first, one question at a time.
  samples.forEach((s, i) => { s.sample = i.toString(16).padStart(64, "0"); });
  await open();
  const card = drawer.locator(".gr");
  await card.getByText("質問 · q10", {exact:true}).waitFor();
  await card.getByText("更新日はいつか", {exact:true}).waitFor();
  await card.getByText("2027年4月1日", {exact:true}).waitFor();
  await card.getByText(/2027-04-01/).waitFor();
  assert.deepEqual(asked, [samples[10].sample]);
  await card.getByRole("button",{name:"あとで"}).click();
  await card.getByText("質問 · q11", {exact:true}).waitFor();
  await drawer.getByText("質問別の結果 (500)").click();
  await drawer.getByText("1–20 / 500").waitFor();
  assert.equal(await drawer.locator(".gr-all strong").count(),20);
  assert.equal(await drawer.getByText("採点用ひな形をコピー").count(),0);
  await drawer.getByRole("button",{name:"次へ"}).click();
  await drawer.getByText("21–40 / 500").waitFor();
  const search = drawer.getByRole("searchbox");
  await search.fill("q499");
  await drawer.getByText(/評価込み 0.050000 USD/).waitFor();
  await drawer.getByRole("button",{name:"採点する q499"}).click();
  await card.getByText("質問 · q499", {exact:true}).waitFor();
  await card.getByText("詳しく記録する").click();
  await card.getByLabel("評価者 ID",{exact:true}).fill("山田");
  await card.getByRole("button",{name:"間違っている"}).click();
  await card.getByText(/ID は英数字/).waitFor();
  assert.equal(saves,0);
  await card.getByLabel("評価者 ID",{exact:true}).fill("op");
  await card.getByRole("button",{name:"間違っている"}).click();
  await card.getByText(/保存できませんでした.*stale/).waitFor();
  assert.equal(await card.getByLabel("評価者 ID",{exact:true}).inputValue(),"op");
  await card.getByRole("button",{name:"間違っている"}).click();
  await card.getByText(/q499 を「間違っている」で保存しました/).waitFor();
  await drawer.getByText(/保存済み.*誤答/).waitFor();
  assert.equal(saves,2);
  assert.deepEqual(sent,{revision:"b".repeat(64),review:{sample:samples[499].sample,grade:"incorrect",case:"auto-1",rubric:"operator-check-v1",evidence:"auto-2",reviewer:"op"}});

  // A console that only shows: no text is asked for, and templates to copy.
  person = false;
  const before = asked.length;
  await open();
  await drawer.getByText("この画面は見るだけです").waitFor();
  assert.equal(await card.count(),0);
  assert.equal(await drawer.locator("strong").filter({hasText:/^q\d/}).count(),20);
  await drawer.getByText(/AI .*手動採点との一致 1\/2 件 .*見逃し 1 件/).waitFor();
  const priority = drawer.getByRole("checkbox",{name:"優先確認のみ"});
  await priority.check();
  await drawer.getByText("1–4 / 4").waitFor();
  await drawer.getByText(/未採点.*AI 一次評価 判定保留.*要確認/).waitFor();
  await drawer.getByText(/正答.*自動採点.*抜き取り/).waitFor();
  await drawer.getByRole("button",{name:"採点用ひな形をコピー q9",exact:true}).click();
  assert.equal(await page.evaluate(()=>window.copied.case),"auto");
  await drawer.getByText(/一次評価役 judge/).waitFor();
  await drawer.getByText(/採点条件が変更されました/).waitFor();
  for (const [id, rubric] of [[11,"v2"],[13,"v1"]]) {
    await drawer.getByRole("button",{name:"再採点用ひな形をコピー q"+id,exact:true}).click();
    assert.equal(await page.evaluate(()=>window.copied.rubric),rubric);
  }
  const input = drawer.getByRole("searchbox");
  await input.fill("absent");
  await drawer.getByText(/該当なし/).waitFor();
  await priority.uncheck();
  await input.fill("special-case");
  await drawer.getByText(/special-case.*正答/).waitFor();
  assert.equal(await drawer.getByText("採点用ひな形をコピー").count(),0);
  await input.fill("q499");
  await drawer.getByRole("button",{name:"採点用ひな形をコピー q499"}).click();
  assert.deepEqual(await page.evaluate(()=>window.copied),{sample:samples[499].sample,case:"",rubric:"",reviewer:"",evidence:"",grade:"uncertain"});
  assert.equal(asked.length,before);
  assert.deepEqual(errors,[]);
  console.log("OK numeric order, keyboard, 500 samples, pagination, search, grading one at a time, view-only templates");
} finally {await browser.close();}
