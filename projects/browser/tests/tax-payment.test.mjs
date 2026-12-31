import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash, webcrypto } from 'node:crypto';
import vm from 'node:vm';
import { submitTaxPayment } from '../extension/tax-payment.js';
import '../extension/bridge-inbox.js';

function fixture() {
  const expected = {
    tax_yen: 12000, fee_yen: 123, total_yen: 12123, expires: Math.floor(Date.now()/1000)+60,
    bill_sha256: createHash('sha256').update('el-card-v1/00000/000000000015/000').digest('hex'),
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
  const invoke = vm.runInNewContext('('+submitTaxPayment.toString()+')',
    { crypto:webcrypto, TextEncoder, URL, window, location, document });
  return {expected, rows, buttons, location, document, run:()=>invoke(expected), clicks:()=>clicks};
}

test('only one simultaneous matching request clicks, without echoing page contents', async () => {
  const f = fixture();
  const results = await Promise.all([f.run(), f.run()]);
  assert.deepEqual(results.sort(), [false,true]);
  assert.equal(f.clicks(),1);
});

test('reject wrong site, stale request, ambiguous page, changed bill, amount or control', async () => {
  for (const change of [
    f => f.location.origin += '.invalid',
    f => f.location.pathname = '/other/',
    f => f.expected.expires -= 100,
    f => f.expected.expires += 180,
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
    assert.equal(await f.run(), false);
    assert.equal(f.clicks(),0);
  }
  const f = fixture();
  const running = f.run();
  f.rows[3].cells[1].innerText = '13,000円';
  assert.equal(await running, false);
  assert.equal(f.clicks(),0);
});

test('the side panel does not call a dispatched click a payment receipt', () => {
  const now = Date.now();
  const view = globalThis.cptBridgeInbox.sessionView({lastPolledAt:new Date(now).toISOString(),
    sessions:[{origin:'https://eltax.f-regi.com',expires_at:new Date(now+60000).toISOString(),
      last:{op:'tax_payment',status:'completed',tool:'bridge_tax_payment'}}]}, now);
  assert.match(view.cards[0].step, /納付結果未確認/);
  assert.match(view.cards[0].hint, /再送せず/);
});
