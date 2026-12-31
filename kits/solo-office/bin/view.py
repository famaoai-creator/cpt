"""The answers of office.py and books.py in words, for a person at a terminal. A program reads
the JSON; nothing here is computed again."""

KIND = {"party": "取引先", "lead": "引き合い", "quote": "見積", "order": "受注", "invoice": "請求", "bill": "受け取った請求", "expense": "経費"}
STATE = {"lost": "失注", "done": "終わり", "answered": "回答済み", "closed": "締めました", "open": "締めを外しました"}
METHOD = {"exempt": "免税", "special-2": "2割特例", "special-3": "3割特例", "simplified": "簡易課税", "general": "原則課税"}


def yen(n):
    return f"{n:,}円"


def listed(title, rows):
    rows = [r for r in rows if r]
    return ["", title] + [f"  - {r}" for r in rows] if rows else []


def money(title, table):
    return listed(title, [f"{k}  {yen(v)}" for k, v in table.items()])


def booked(e):
    return " ".join(str(x) for x in (KIND.get(e["kind"], e["kind"]), e["id"], e["for"], yen(e["total"]) if e["total"] else None) if x)


def check(o):
    return ["この伝票は台帳に入れられます" if o["ok"] else "伝票は正しい形ですが、質問があります"] + listed("入るもの", map(booked, o["would"])) + listed("注意", o["notes"]) + listed("質問", o["questions"])


def take(o):
    out = [] if o["taken"] or o["refused"] else ["新しく受理された伝票はありません"]
    for t in o["taken"]:
        out += [f"{t['work']} を台帳に入れました"] + [f"  {booked(e)}" for e in t["booked"]] + [f"  注意: {n}" for n in t["notes"]] + [f"  質問: {q}" for q in t["questions"]]
    for r in o["refused"]:
        out += [f"{r['work']} は入れられません: {r['why']}", f"  → {r['next']}"]
    return out + listed("作った書類", [d.get("page") or f"{d['id']} は作れませんでした: {d['refused']}" for d in o["documents"]])


def row(r):
    amount = f"入金 {yen(r['in'])}" if r["in"] else f"出金 {yen(r['out'])}"
    return f"{r['date']} {amount} {r['text']}"


def bank(o):
    known = [r for r in o["rows"] if not r["suspense"]]
    out = [f"新しい行 {o['new']} 件（前に入れた行 {o['already']} 件、開業より前 {o['before_opening']} 件）"]
    out += listed("片付いた行", [f"{row(r)} → {'・'.join(r['settles']) or '定義の規則で記帳'}" for r in known])
    out += listed("何か分からない行（office match <行> … で答えてください）", [f"{r['row']}  {row(r)}" + (f"\n      {r['hint']}" if r["hint"] else "") for r in o["rows"] if r["suspense"]])
    if o["opening_balance"]:
        out += ["", f"口座の最初の残高 {yen(o['opening_balance'])} を元入金にしました"]
    return out + ["", f"残高 {yen(o['book_balance'])}（明細と一致）" if o["balanced"] else f"残高が合いません: 帳簿 {yen(o['book_balance'])}、明細 {yen(o['statement_balance'])}。{o['why']}"]


def match(o):
    return [f"{o['row']} を記帳しました" + (f"（{'・'.join(o['settles'])}）" if o["settles"] else "")] + ([f"銀行での名前「{o['learned']}」を覚えました。次からは自動で消し込みます"] if o.get("learned") else [])


def undo(o):
    return [f"{o['row']} の答えを戻しました"]


def pay(o):
    if o.get("cancelled"):
        return [f"{o['batch']} を取り消しました"] + ([o["warning"]] if o["warning"] else [])
    left = listed("入れられなかったもの", [f"{s['bill']}: {s['why']}" for s in o.get("skipped", [])])
    if not o["batch"]:
        return ([o["nothing"]] if o.get("nothing") else ["振り込めるものがありません"]) + left
    return [f"{o['batch']}: {o['on']} に {len(o['bills'])} 件、合計 {yen(o['total'])}"] + [f"  {b['bill']} {b['name']} {yen(b['amount'])}（期限 {b['due']}）" + (f" ⚠ {b['warn']}" if b["warn"] else "") for b in o["bills"]] + left


def pay_file(o):
    return [f"{o['file']}", f"{o['count']} 件、合計 {yen(o['total'])}"] if o["file"] else [o["why"]]


def draft(o):
    return [f"{o['id']} の{'お支払い確認' if o['late'] else '送付'}メール（宛先 {o['to']}）" + ("の下書きを作りました" if o["made"] else "")]


def meeting(o):
    return [f"{o['with']}" + (f"（宛先 {o['to']}）" if o.get("to") else "")] + [f"  {s['said']}  --at {s['at']}" for s in o["slots"]]


def dates(o):
    return [f"{d['date']}  {d['title']}" + ({"added": "（予定に入れました）", "already": "（予定にあります）"}.get(d.get("agenda"), "")) for d in o["items"]] or ["近い期限はありません"]


def year(o):
    b = o["balance_sheet"]
    others = {k: v for k, v in b.items() if isinstance(v, int) and k != "profit"}
    return ([f"{o['year']} 年の利益（青色申告特別控除の前） {yen(o['profit_before_blue_deduction'])}"] + money("収入", o["income"]) + money("経費", o["costs"])
            + money("月ごとの売上", {f"{int(m)}月": v for m, v in o["sales_by_month"].items() if v}) + money("年末の資産", b["assets"]) + money("年末の負債", b["debts"]) + money("元入金と事業主", others)
            + listed("年末に未入金の請求", [f"{i['id']} {yen(i['open'])}（期限 {i['due']}）" for i in o["receivable_open"]]) + listed("申告の前にすること", o["todo"]))


def tax(o):
    i, c, b = o["income_tax"], o["consumption_tax"], o["business_tax"]
    owed = lambda n: f"納める {yen(n)}" if n >= 0 else f"戻る {yen(-n)}"  # noqa: E731
    return ([f"{o['year']} 年の税の見込み：取っておく額 {yen(o['set_aside'])}", "", f"所得税  {owed(i['payable'])}",
             f"  利益 {yen(o['profit'])} − 青色申告特別控除 {yen(o['blue_deduction'])} ＝ 事業所得 {yen(o['business_income'])}",
             f"  所得の合計 {yen(i['total_income'])} − 基礎控除 {yen(i['basic_deduction'])} − ほかの控除 {yen(sum(i['other_deductions'].values()))} → 課税 {yen(i['taxable'])}",
             f"  税 {yen(i['tax'])} ＋ 復興税など {yen(i['surtax'])} − 源泉徴収 {yen(i['withheld'])}",
             f"消費税  {owed(c['payable'])}（{METHOD[c['method']]}）", f"事業税  {owed(b['payable'])}（{b['note']}）"]
            + listed("申告の前にすること", o["todo"]) + listed("注意", c["notes"] + o["notes"]) + ["", f"入っていないもの: {'・'.join(o['not_counted'])}。申告書は e-Tax で自分で作ります（根拠の URL は --json にあります）"])


def plan_check(o):
    return ([f"{m['month']}  売上 {yen(m['sales'])}（計画 {yen(m['sales_plan'])}）  現金 {yen(m['cash'])}（計画 {yen(m['cash_plan'])}）" for m in o["months"]] or ["比べる月がまだありません"]) + listed("売上が計画の8割に届かない月", o["behind"])


VIEWS = {"check": check, "take": take, "bank": bank, "match": match, "undo": undo, "pay": pay, "pay-file": pay_file, "draft": draft, "meeting": meeting, "dates": dates, "year": year, "tax": tax, "plan-check": plan_check,
         "close": lambda o: [f"{o['id']}: {STATE[o['state']]}"] + listed("この年に残っていること（申告に入れていないなら reopen-year で開けます）", o.get("todo", []) if o["state"] == "closed" else []), "void": lambda o: [f"{o['id']} を取り消しました（{o['reason']}）"], "entry": lambda o: [f"{o['id']} を記帳しました"]}


def view(o):
    out = VIEWS[o["schema"].split("/")[0].replace("cpt.office-", "")](o)
    return "\n".join(out + o.get("payments", []) + ([f"→ {o['next']}"] if o.get("next") else [])).strip("\n")
