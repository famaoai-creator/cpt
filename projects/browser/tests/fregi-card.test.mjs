import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash, webcrypto } from 'node:crypto';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';
import { submitCard } from '../extension/procedures/fregi-card.js';
import '../extension/bridge-inbox.js';

function fixture() {
  // The bill as cpt-tax-slip makes it from the same slip.
  const bill = createHash('sha256').update('jp-tax/00000/000000000015/000').digest('hex');
  const input = {
    schema: 'cpt.payment-method/1', attempt: 't-1', reference: 'bcs-1', currency: 'JPY', fee: 123, total: 12123,
    items: [{ payee: 'jp-tax:00000', bill, amount: 12000 }], expires: Math.floor(Date.now()/1000)+60,
  };
  const visible = { checkVisibility: () => true, getClientRects: () => [1] };
  const rows = [
    ['収納機関番号','00000'], ['納付番号','00000-00000-15'], ['納付区分','000'],
    ['納付金額','12,000 円'], ['システム利用料','123円'], ['合計金額','12,123円'],
  ].map(pair => ({ ...visible, cells: pair.map(innerText => ({ ...visible, innerText })) }));
  let clicks = 0;
  const buttons = [{ ...visible, innerText:'納付手続き実行', matches:()=>false,
    closest:()=>null, hasAttribute:()=>false, click:()=>{ clicks++; } }];
  const window = {};
  window.top = window;
  const location = { origin:'https://eltax.f-regi.com', pathname:'/fc/direct/fixture' };
  const document = { visibilityState:'visible', hasFocus:()=>true,
    querySelectorAll: selector => selector === 'tr,dt' ? rows : buttons };
  // Chrome serializes the function for the isolated world. No module scope survives.
  const invoke = vm.runInNewContext('('+submitCard.toString()+')',
    { crypto:webcrypto, TextEncoder, URL, window, location, document });
  return {input, rows, buttons, location, document, run:()=>invoke(input).then(r => ({...r})), clicks:()=>clicks};
}

test('only one simultaneous matching request clicks, without echoing page contents', async () => {
  const f = fixture();
  const results = await Promise.all([f.run(), f.run()]);
  assert.deepEqual(results.sort((a, b) => a.state < b.state ? -1 : 1),
    [{state:'dispatched'}, {state:'not_started', reason:'already_submitted_here'}]);
  assert.equal(f.clicks(),1);
});

test('reject wrong site, stale request, ambiguous page, changed bill, amount or control', async () => {
  for (const change of [
    f => f.location.origin += '.invalid',
    f => f.location.pathname = '/other/',
    f => f.input.expires -= 100,
    f => f.input.expires += 180,
    f => f.input.items.push(f.input.items[0]),
    f => f.input.items[0].payee = 'jp-tax:00001',
    f => f.input.currency = 'USD',
    f => f.input.fee = 124,
    f => f.input.schema = 'cpt.payment-method/2',
    f => f.document.visibilityState = 'hidden',
    f => f.rows.push(f.rows[0]),
    f => f.buttons.push(f.buttons[0]),
    f => f.buttons[0].form = {action:'https://example.invalid/'},
    f => f.buttons[0].matches = () => true,
    f => f.buttons[0].innerText = '次へ',
    ...Array.from({length:6}, (_,i) => f => f.rows[i].cells[1].innerText = '999円'),
  ]) {
    const f = fixture();
    change(f);
    assert.equal((await f.run()).state, 'not_started');
    assert.equal(f.clicks(),0);
  }
  const f = fixture();
  const running = f.run();
  f.rows[3].cells[1].innerText = '13,000円';
  assert.equal((await running).state, 'not_started');
  assert.equal(f.clicks(),0);
});

test('the function in the browser is the text the host pins', () => {
  // src/procedure.rs pins the file from "async function" to its end.
  const file = readFileSync(new URL('../extension/procedures/fregi-card.js', import.meta.url), 'utf8');
  assert.equal(file.slice(file.indexOf('export async function ') + 'export '.length).trimEnd(), String(submitCard));
});

test('the side panel does not call a dispatched click a payment receipt', () => {
  const now = Date.now();
  const manifest = JSON.parse(readFileSync(new URL('../extension/procedures/manifest.json', import.meta.url), 'utf8'));
  const view = globalThis.cptBridgeInbox.sessionView({lastPolledAt:new Date(now).toISOString(),
    sessions:[{origin:'https://eltax.f-regi.com',expires_at:new Date(now+60000).toISOString(),
      last:{op:'run_procedure',status:'completed',tool:'execute',procedure:manifest['fregi-card']}}]}, now);
  assert.match(view.cards[0].step, /納付手続き実行.*納付結果未確認/);
  assert.match(view.cards[0].hint, /再送せず/);
});
