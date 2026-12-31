// F-REGI direct payment: press the last button of the confirmation page, once, if the page
// shows the very bill and amounts that were asked for. The person has typed the card before.
// Runs in the top frame's isolated world, so nothing outside the function is there. Never
// returns page text, input values or URLs.
export async function submitCard(input) {
  const no = reason => ({ state: 'not_started', reason });
  const items = input?.items;
  const yen = n => Number.isSafeInteger(n) && n >= 0;
  if (input?.schema !== 'cpt.payment-method/1' || input.currency !== 'JPY' || !Array.isArray(items) || items.length !== 1
      || !yen(items[0]?.amount) || !yen(input.fee) || input.total !== items[0].amount + input.fee) return no('invalid_input');
  const [item] = items;
  const onSite = () => window === window.top && location.origin === 'https://eltax.f-regi.com'
    && location.pathname.startsWith('/fc/direct/') && document.visibilityState === 'visible'
    && document.hasFocus();
  const current = () => Number.isSafeInteger(input.expires)
    && Date.now() < input.expires * 1000 && input.expires * 1000 <= Date.now() + 120000;
  if (window.__cptCardSubmitted) return no('already_submitted_here');
  if (!onSite()) return no('page_not_in_front');
  if (!current()) return no('expired');
  const visible = e => e.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })
    && e.getClientRects().length > 0;
  const clean = s => s.normalize('NFKC').replace(/\s+/gu, '');
  function read() {
    const rows = document.querySelectorAll('tr,dt');
    if (rows.length > 256) return null;
    const values = new Map();
    for (const row of rows) {
      if (!visible(row)) continue;
      const [label, value] = row.tagName === 'DT' ? [row, row.nextElementSibling] : row.cells;
      if (!label || !value || !visible(value)) continue;
      if (label.innerText.length > 128) return null;
      const key = clean(label.innerText).replace(/:$/, '');
      if (!['収納機関番号','納付番号','納付区分','納付金額','税額','システム利用料','合計金額','お支払金額'].includes(key)) continue;
      if (values.has(key) || value.innerText.length > 64) return null;
      values.set(key, clean(value.innerText));
    }
    const number = values.get('納付番号')?.replaceAll('-', '');
    const agency = values.get('収納機関番号');
    const category = values.get('納付区分');
    if (!/^\d{11,12}$/.test(number) || !/^\d{5}$/.test(agency) || !/^\d{3}$/.test(category)) return null;
    function amount(keys, want) {
      const matches = keys.filter(k => values.has(k));
      if (matches.length !== 1) return false;
      const v = values.get(matches[0]);
      return /^[¥￥]?(?:\d+|\d{1,3}(?:,\d{3})+)円?$/.test(v)
        && Number(v.replace(/[^0-9]/g, '')) === want;
    }
    if (!amount(['税額','納付金額'], item.amount)
        || !amount(['システム利用料'], input.fee)
        || !amount(['合計金額','お支払金額'], input.total)) return null;
    const controls = document.querySelectorAll('button,input[type="submit"],input[type="button"]');
    if (controls.length > 128) return null;
    const buttons = [...controls]
      .filter(b => visible(b) && clean(b.tagName === 'INPUT' ? b.value : b.innerText) === '納付手続き実行');
    const button = buttons[0];
    if (buttons.length !== 1 || button.matches(':disabled,[aria-disabled="true"]') ||
        button.closest('[inert]') || button.hasAttribute('formaction') ||
        (button.form && new URL(button.form.action).origin !== location.origin)) return null;
    // The same `bill` and `payee` cpt-tax-slip makes from the slip.
    return { button, payee: 'jp-tax:' + agency, bill: 'jp-tax/' + agency + '/' + number + '/' + category };
  }
  const first = read();
  if (!first) return no('page_mismatch');
  const bytes = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(first.bill));
  const hash = Array.from(new Uint8Array(bytes), b => b.toString(16).padStart(2, '0')).join('');
  const last = read();
  if (!last || hash !== item.bill || last.payee !== item.payee || last.bill !== first.bill || last.button !== first.button) {
    return no('page_mismatch');
  }
  // Another run of this may have been waiting for its hash too.
  if (window.__cptCardSubmitted) return no('already_submitted_here');
  if (!onSite() || !current()) return no('page_not_in_front');
  window.__cptCardSubmitted = true;
  last.button.click();
  return { state: 'dispatched' }; // Click dispatched only. No assumption about the payment.
}
