"""What the solo-office programs share: the definitions, the ledger, the slips' rules.

The ledger is one append-only file (cpt.office-event/1, one JSON event a line, each line
naming the hash of the line before). Quotes, invoices, payables, bank rows and the journal
are what replaying it says; nothing is edited in place, a mistake is voided by a new event.
Money is whole yen (int). Standard library only."""
import calendar
import contextlib
import datetime as dt
import hashlib
import json
import os
import re
import unicodedata
from fractions import Fraction

EVENT = "cpt.office-event/1"
SLIP = "cpt.office-slip/1"
PROFILE = "cpt.solo-profile/1"
TAX = "cpt.jp-tax/1"
MAX_SLIP = 256 * 1024
MAX_SOURCE = 1024 * 1024
MAX_LEDGER = 64 * 1024 * 1024
MAX_SLIPS = 50
MAX_ITEMS = 50
MAX_YEN = 9_999_999_999  # what a transfer record holds (10 digits)

BANK, RECEIVABLE, PAYABLE, UNPAID = "普通預金", "売掛金", "買掛金", "未払金"
OWNER_OUT, OWNER_IN, CAPITAL = "事業主貸", "事業主借", "元入金"
SUSPENSE_IN, SUSPENSE_OUT = "仮受金", "仮払金"
SALES, OPENING, TOOLS, DEPRECIATION, FEES = "売上高", "開業費", "工具器具備品", "減価償却費", "支払手数料"
ASSETS = (BANK, "現金", RECEIVABLE, SUSPENSE_OUT, "前払費用", TOOLS, OPENING, "敷金", OWNER_OUT)
DEBTS = (PAYABLE, UNPAID, SUSPENSE_IN, "前受金", "預り金", "長期借入金", OWNER_IN, CAPITAL)
INCOME = (SALES, "雑収入")
EXPENSES = ("仕入高", "租税公課", "荷造運賃", "水道光熱費", "旅費交通費", "通信費", "広告宣伝費", "接待交際費", "損害保険料",
            "修繕費", "消耗品費", DEPRECIATION, "福利厚生費", "外注工賃", "利子割引料", "地代家賃", "貸倒金", FEES,
            "新聞図書費", "研修費", "会議費", "雑費")
KINDS = ("party", "lead", "quote", "order", "invoice", "bill", "expense")
REGISTRATION = re.compile(r"T\d{13}\Z")


class Bad(Exception):
    """Something given is not right. The message says what, and what to do."""


# ---------------------------------------------------------------- small things

def yen(n):
    return f"{n:,}円"


def day(value, what="date"):
    try:
        if not isinstance(value, str) or not re.match(r"\d{4}-\d{2}-\d{2}\Z", value):
            raise ValueError
        return dt.date.fromisoformat(value)
    except ValueError:
        raise Bad(f"{what} は YYYY-MM-DD の日付です（{value!r}）") from None


def add_months(d, n, want_day=None):
    y, m = divmod(d.year * 12 + d.month - 1 + n, 12)
    return dt.date(y, m + 1, min(want_day or d.day, calendar.monthrange(y, m + 1)[1]))


def month_end(d):
    return add_months(d, 0, 31)


def line(value, what, limit=200, empty=False):
    if value is None and empty:
        return ""
    if not isinstance(value, str) or (not value.strip() and not empty):
        raise Bad(f"{what} がありません")
    if len(value) > limit or any(unicodedata.category(c) in ("Cc", "Zl", "Zp") for c in value):
        raise Bad(f"{what} は {limit} 文字までの1行です")
    return value.strip()


def whole(value, what, low=0, high=MAX_YEN):
    if isinstance(value, bool) or not isinstance(value, int) or not low <= value <= high:
        raise Bad(f"{what} は {low} から {high} までの整数です（{value!r}）")
    return value


def known(d, keys, what):
    if not isinstance(d, dict):
        raise Bad(f"{what} は表（オブジェクト）です")
    extra = sorted(set(d) - set(keys))
    if extra:
        raise Bad(f"{what} に知らない項目があります: {', '.join(map(str, extra))}")
    return d


def read_capped(path, limit, what):
    try:
        with open(path, "rb") as f:
            raw = f.read(limit + 1)
    except OSError as e:
        raise Bad(f"{what}を読めません: {e}") from None
    if len(raw) > limit:
        raise Bad(f"{what}は {limit // 1024} KiB までです: {path}")
    return raw


def save(path, raw):
    """A whole file or none, for the owner's eyes only: it may name an account."""
    temp = path + ".new"
    with contextlib.suppress(FileNotFoundError):
        os.remove(temp)
    fd = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0), 0o600)
    with os.fdopen(fd, "wb") as f:
        f.write(raw)
        f.flush()
        os.fsync(f.fileno())
    os.replace(temp, path)


def sha256(raw):
    return hashlib.sha256(raw).hexdigest()


# ---------------------------------------------------------------- definitions

class Tax:
    """The tax years' numbers (cpt.jp-tax/1): the person's definition, never this program's."""

    def __init__(self, d):
        if d.get("schema") != TAX:
            raise Bad(f"{TAX} の定義がありません（cpt def add <c> examples/jp-tax.toml）")
        self.d = d
        self.holidays = {day(x, "holidays") for x in d.get("holidays", [])}

    def year(self, y):
        t = self.d.get("year", {}).get(str(y))
        if not isinstance(t, dict):
            raise Bad(f"{TAX} に {y} 年分がありません。その年の国税庁の数字を足してください")
        return t

    def rate_ok(self, rate, on):
        if rate == 0:
            return True
        return any(r["rate"] == rate and day(r["from"]) <= on <= day(r.get("until", "9999-12-31")) for r in self.d["consumption"])

    def without_invoice(self, on):
        """The part of the tax on a purchase without a qualified invoice that still counts, in percent."""
        for r in self.d["without_invoice"]:
            if day(r["from"]) <= on <= day(r["until"]):
                return r["percent"]
        return 0

    def open_day(self, d):
        """`d`, or the first day after it that is not a weekend, a holiday or the year's end."""
        while self.closed(d):
            d += dt.timedelta(days=1)
        return d

    def closed(self, d):
        return d.weekday() >= 5 or d in self.holidays or (d.month, d.day) in ((12, 31), (1, 1), (1, 2), (1, 3))


class Profile:
    """The business (cpt.solo-profile/1), checked once here."""

    def __init__(self, d):
        if d.get("schema") != PROFILE:
            raise Bad(f"{PROFILE} の定義がありません（cpt def add <c> examples/solo-profile.toml を直したもの）")
        self.d = d
        self.trade_name = line(d.get("trade_name"), "trade_name", 80)
        self.owner = line(d.get("owner"), "owner", 80)
        self.address = line(d.get("address"), "address", 200)
        self.contact = line(d.get("contact"), "contact", 200)
        self.opening = day(d.get("opening_date"), "opening_date")
        self.blue = d.get("blue_return") is True
        self.etax = d.get("etax") is True
        self.registration = line(d.get("registration_number"), "registration_number", 14, True)
        if self.registration and not REGISTRATION.match(self.registration):
            raise Bad("registration_number は T と数字13桁です")
        self.registered_from = day(d["registered_from"], "registered_from") if d.get("registered_from") else None
        if bool(self.registration) != bool(self.registered_from):
            raise Bad("registration_number と registered_from は両方書くか、両方書きません")
        self.methods = known(d.get("consumption_tax", {}), [str(y) for y in range(2023, 2100)], "consumption_tax")
        for y, m in self.methods.items():
            if m not in ("exempt", "special-2", "special-3", "simplified", "general"):
                raise Bad(f"consumption_tax.{y} は exempt・special-2・special-3・simplified・general のどれかです")
        self.simplified_class = str(d.get("simplified_class", "5"))
        self.business_tax = d.get("business_tax_percent", 5)
        t = known(d.get("terms", {}), ("pay_months", "pay_day"), "terms")
        self.terms = {"pay_months": whole(t.get("pay_months", 1), "terms.pay_months", 0, 6), "pay_day": whole(t.get("pay_day", 31), "terms.pay_day", 1, 31)}
        self.quote_days = whole(d.get("quote_valid_days", 30), "quote_valid_days", 1, 365)
        self.accounts = tuple(line(a, "accounts", 20) for a in d.get("accounts", []))
        clash = set(self.accounts) & set(ASSETS + DEBTS + INCOME + EXPENSES)
        if clash:
            raise Bad(f"accounts にある科目は最初からあります: {', '.join(sorted(clash))}")
        self.business_share = {}
        for a, p in d.get("business_share", {}).items():
            if a not in self.expenses():
                raise Bad(f"business_share.{a} は経費の科目ではありません")
            self.business_share[a] = whole(p, f"business_share.{a}", 0, 100)
        self.prices = {}
        for p in d.get("price", []):
            self.prices[line(p.get("name"), "price.name", 100)] = whole(p.get("unit_price"), "price.unit_price")
        self.bank = known(d.get("bank", {}), ("bank_name", "bank_code", "branch_name", "branch_code", "type", "number", "holder_kana", "client_code", "csv"), "bank")
        self.bank_rules = []
        for r in d.get("bank_rule", []):
            known(r, ("contains", "account", "rate", "direction"), "bank_rule")
            account = line(r.get("account"), "bank_rule.account", 20)
            if account not in self.all_accounts() or account == BANK:
                raise Bad(f"bank_rule.account {account} という科目はありません")
            if r.get("direction") not in ("in", "out"):
                raise Bad("bank_rule.direction は in か out です")
            if account == SALES and "rate" not in r:
                raise Bad(f"bank_rule の {SALES} には rate（消費税率。10・8・0 など）が要ります")
            self.bank_rules.append({"contains": plain(line(r.get("contains"), "bank_rule.contains", 60)), "account": account, "rate": r.get("rate", 0), "direction": r["direction"]})

    def expenses(self):
        return EXPENSES + self.accounts

    def all_accounts(self):
        return ASSETS + DEBTS + INCOME + self.expenses()

    def method(self, year):
        m = self.methods.get(str(year))
        if m is None:
            if self.registration and self.registered_from.year <= year:
                raise Bad(f"{year} 年の消費税の計算方法が定義にありません（consumption_tax.{year}）")
            return "exempt"
        return m

    def registered(self, on):
        return bool(self.registration) and on >= self.registered_from

    def account(self):
        b = self.bank
        if not b.get("number"):
            return ""
        return f"{b.get('bank_name', '')} {b.get('branch_name', '')} {b.get('type', '普通')} {b['number']} {b.get('holder_kana', '')}".strip()


# ---------------------------------------------------------------- text and numbers in a source

BIG = str.maketrans("ァィゥェォッャュョヮ", "アイウエオツヤユヨワ")


def plain(text):
    """Text to compare by: full/half width, case, spaces and a company's form set aside."""
    t = unicodedata.normalize("NFKC", text).upper()
    t = re.sub(r"株式会社|有限会社|合同会社|\((カ|ユ|ド)\)|(カ|ユ|ド)\)|\((カ|ユ|ド)", "", t)
    return re.sub(r"[\s・\-‐－ー.,'’()]", "", t).translate(BIG)  # a bank prints ョ as ヨ


# What a bank writes on anybody's transfer: no part of a name.
TRANSFER = re.compile(r"振込入金|振込|振替|入金|送金|電信|普通|ネット|[フブ]リコミ|フリカエ|ニ[ユュ]ウキン|ソウキン|デンシン|テスウリ[ヨョ]ウ|\b(?:IB|ATM|EB|FB)\b|\d+")


def payer(text):
    """The payer's name in a bank row, or "" when the row does not say one."""
    name = " ".join(TRANSFER.sub(" ", unicodedata.normalize("NFKC", text)).split())
    return name if len(plain(name)) >= 3 else ""


def names(row_text, *known_names):
    """Whether the bank's text names one of these. A name of one or two letters (林) is part
    of too many others (小林): it has to be all the row says."""
    said, whole_ = plain(row_text), plain(TRANSFER.sub(" ", unicodedata.normalize("NFKC", row_text)))
    return any(n and (n in said if len(n) >= 3 else n == whole_) for n in (plain(k) for k in known_names if k))


def numbers_in(text):
    """The amounts a text says: 330,000 / 33万 / 1万5千円 / 1.5万."""
    t = unicodedata.normalize("NFKC", text)
    t = re.sub(r"(?<=\d),(?=\d{3})", "", t)
    out = {int(x) for x in re.findall(r"\d+", t) if len(x) <= 12}
    for m in re.finditer(r"(\d+(?:\.\d+)?)\s*(億|万|千)(?:(\d+)(千)?)?", t):
        unit = {"億": 10 ** 8, "万": 10 ** 4, "千": 1000}[m.group(2)]
        base = Fraction(m.group(1)) * unit
        if base.denominator == 1:
            out.add(int(base))
            if m.group(3):
                out.add(int(base) + int(m.group(3)) * (1000 if m.group(4) else 1))
    return out


def dates_in(text):
    """(year or None, month, day) of every date a text says."""
    t = unicodedata.normalize("NFKC", text)
    out = set()
    for y, m, d in re.findall(r"(\d{4})\s*[-/.年]\s*(\d{1,2})\s*[-/.月]\s*(\d{1,2})", t):
        out.add((int(y), int(m), int(d)))
    for y, m, d in re.findall(r"(?:令和|R)\s*(\d{1,2}|元)\s*[年.]\s*(\d{1,2})\s*[月.]\s*(\d{1,2})", t):
        out.add((2018 + (1 if y == "元" else int(y)), int(m), int(d)))
    for m, d in re.findall(r"(?<![\d/.年-])(?<!年 )(\d{1,2})\s*[/月]\s*(\d{1,2})(?![\d/])", t):
        out.add((None, int(m), int(d)))
    return out


def date_said(d, dates):
    return (d.year, d.month, d.day) in dates or (None, d.month, d.day) in dates


# ---------------------------------------------------------------- the ledger

@contextlib.contextmanager
def locked(folder):
    """One writer at a time: the OS lets go of the lock when the process ends."""
    path = os.path.join(folder, "ledger.lock")
    with open(path, "a+b") as f:
        if os.name == "nt":
            import msvcrt
            f.seek(0)
            msvcrt.locking(f.fileno(), msvcrt.LK_LOCK, 1)
            try:
                yield
            finally:
                f.seek(0)
                msvcrt.locking(f.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl
            fcntl.flock(f, fcntl.LOCK_EX)
            yield


class Ledger:
    """The events, and what they say now."""

    def __init__(self, folder):
        self.folder = folder
        self.path = os.path.join(folder, "ledger.jsonl")
        self.events, self.head = [], "0" * 64
        self.parties, self.leads, self.quotes, self.invoices, self.bills = {}, {}, {}, {}, {}
        self.expenses, self.batches, self.rows, self.works = {}, {}, {}, {}
        self.voided, self.closed_years = set(), set()
        self.size, self.held = 0, None
        if os.path.exists(self.path):
            raw = read_capped(self.path, MAX_LEDGER, "台帳")
            if raw and not raw.endswith(b"\n"):
                raise Bad(f"台帳の最後の行が途中で切れています: {self.path}（控えと見比べて直してください）")
            for n, text in enumerate(raw.splitlines(), 1):
                try:
                    e = json.loads(text)
                    ok = e["schema"] == EVENT and e["prev"] == self.head and e["seq"] == n
                except (ValueError, KeyError, TypeError):
                    ok = False
                if not ok:
                    raise Bad(f"台帳の {n} 行目がつながりません（書き換えられたか、壊れています）: {self.path}")
                self.head = sha256(text)
                self.apply(e)
            self.size = len(raw)

    def apply(self, e):
        self.events.append(e)
        k, d = e["kind"], e["data"]
        if k == "party":
            self.parties[d["key"]] = {**self.parties.get(d["key"], {}), **d}
        elif k == "lead":
            self.leads[e["id"]] = {**d, "id": e["id"], "date": e["date"], "state": "open"}
        elif k == "lead-close":
            self.leads[d["lead"]]["state"] = d["state"]
        elif k == "quote":
            self.quotes[e["id"]] = {**d, "id": e["id"], "date": e["date"], "state": "sent", "invoiced": 0}
            if d.get("lead"):
                self.leads[d["lead"]]["state"] = "quoted"
        elif k == "quote-close":
            self.quotes[d["quote"]]["state"] = d["state"]
        elif k == "order":
            self.quotes[d["quote"]].update(state="ordered", ordered=e["date"])
        elif k == "invoice":
            self.invoices[e["id"]] = {**d, "id": e["id"], "date": e["date"], "got": {}, "open": d["receivable"], "paid": None}
            if d.get("quote"):
                self.quotes[d["quote"]]["invoiced"] += d["subtotal"]
        elif k == "bill":
            self.bills[e["id"]] = {**d, "id": e["id"], "date": e["date"], "open": d["total"], "paid": None, "batch": None}
        elif k == "expense" and d["paid_by"] == "bank":
            self.expenses[e["id"]] = {**d, "id": e["id"], "date": e["date"], "open": d["total"], "paid": None}
        elif k == "pay":
            self.batches[e["id"]] = {**d, "id": e["id"], "date": e["date"], "state": "asked"}
            for b in d["bills"]:
                self.bills[b["bill"]]["batch"] = e["id"]
        elif k == "pay-state":
            self.batches[d["batch"]]["state"] = d["state"]
            if d["state"] == "approved":
                self.batches[d["batch"]]["from"] = d["from"]
            if d["state"] == "cancelled":
                for b in self.batches[d["batch"]]["bills"]:
                    self.bills[b["bill"]]["batch"] = None
        elif k == "pay-payment":  # its payment in cpt-payment, or that this was settled there
            self.batches[d["batch"]].update({x: d[x] for x in ("payment", "settled") if x in d})
        elif k == "bank":
            self.rows[d["row"]] = {**d, "id": e["id"], "date": e["date"], "legs": e["entries"][1:]}
        elif k == "match":
            self.rows[d["row"]].update(d, suspense=False, legs=e["entries"])
        elif k == "undo":
            r = self.rows[d["row"]]
            for ref in r["settles"]:
                self.unsettle(ref, d["row"])
            r.update(settles=[], suspense=True, hint=None, parts={}, withheld=None, learned=None)
        elif k == "work":
            self.works[d["work"]] = {**d, "date": e["date"]}
        elif k == "answered":
            self.works[d["work"]]["answered"] = d["note"]
        elif k == "year":
            (self.closed_years.add if d["closed"] else self.closed_years.discard)(d["year"])
        elif k == "void":
            self.void(d["id"])
        if k in ("bank", "match"):
            for ref in d["settles"]:
                self.settle(ref, d["row"], e["date"], (d.get("parts") or {}).get(ref), d.get("withheld"))

    def settle(self, ref, row, date, part, withheld):
        if ref in self.invoices:
            i = self.invoices[ref]
            if withheld:  # the customer held tax back that the invoice did not show
                i.update(withheld=withheld, receivable=i["total"] - withheld, unshown=row)
            i["got"][row] = part or i["receivable"] - sum(i["got"].values())
            i["open"] = i["receivable"] - sum(i["got"].values())
            i["paid"] = None if i["open"] else date
            if i["withheld"] and not i["open"]:
                i.setdefault("held_by", row)  # the row that booked the tax held back
        else:
            x = self.bills.get(ref) or self.expenses[ref]
            x.update(open=0, paid=date)
            self.batch_state(x)

    def unsettle(self, ref, row):
        if ref in self.invoices:
            i = self.invoices[ref]
            del i["got"][row]
            if i.get("held_by") == row:
                del i["held_by"]
            if i.pop("unshown", None):
                i.update(withheld=0, receivable=i["total"])
            i.update(open=i["receivable"] - sum(i["got"].values()), paid=None)
        else:
            x = self.bills.get(ref) or self.expenses[ref]
            x.update(open=x["total"], paid=None)
            self.batch_state(x)

    def batch_state(self, bill):
        """A payment run is done when the bank shows all of its bills paid, and only then."""
        b = self.batches.get(bill.get("batch"))
        if b and all(self.bills[x["bill"]]["paid"] for x in b["bills"]):
            b.update(state="done", was=b["state"])
        elif b and b["state"] == "done":
            b["state"] = b["was"]

    def void(self, ref):
        self.voided.add(ref)
        if ref in self.invoices:
            i = self.invoices.pop(ref)
            if i.get("quote"):
                self.quotes[i["quote"]]["invoiced"] -= i["subtotal"]
        for table in (self.bills, self.expenses, self.quotes, self.leads):
            table.pop(ref, None)

    def next_id(self, prefix, date, taken=()):
        """The next number of the year. A voided number is never used again."""
        head = f"{prefix}-{date.year}-"
        used = [int(e["id"][len(head):]) for e in self.events if (e.get("id") or "").startswith(head)]
        used += [int(t[len(head):]) for t in taken if t.startswith(head)]
        return f"{head}{max(used, default=0) + 1:03d}"

    @contextlib.contextmanager
    def together(self):
        """Every append inside is one write, all or none. After an error this ledger is not used again."""
        self.held = b""
        yield
        out, self.held = self.held, None
        self.write(out)

    def append(self, drafts):
        """Take events in and write them, all or none. The caller holds the lock."""
        out, head = b"", self.head
        ready = []
        for n, e in enumerate(drafts, len(self.events) + 1):
            check_entries(e.get("entries", []))
            if e.get("entries") and int(e["date"][:4]) in self.closed_years:
                raise Bad(f"{e['date'][:4]} 年は申告済みとして締めてあります。{e['date']} の記帳はできません（申告を直すなら、税務署への訂正や更正の請求とあわせて reopen-year {e['date'][:4]}）")
            e = {"schema": EVENT, "seq": n, "prev": head, "recorded": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
                 "id": None, "entries": [], **e}
            raw = json.dumps(e, ensure_ascii=False, sort_keys=True).encode("utf-8")
            head = sha256(raw)
            out += raw + b"\n"
            ready.append(e)
        if self.size + len(self.held or b"") + len(out) > MAX_LEDGER:
            raise Bad(f"台帳が {MAX_LEDGER // 1048576} MiB を超えます")
        if self.held is None:
            self.write(out)
        else:
            self.held += out
        self.head = head
        for e in ready:
            self.apply(e)
        return ready

    def write(self, out):
        if not out:
            return
        fd = os.open(self.path, os.O_WRONLY | os.O_CREAT | os.O_APPEND | getattr(os, "O_BINARY", 0), 0o600)
        try:
            done = 0
            while done < len(out):
                done += os.write(fd, out[done:])
            os.fsync(fd)
        except OSError:
            os.ftruncate(fd, self.size)  # all or none
            raise
        finally:
            os.close(fd)
        self.size += len(out)

    def balance(self, account, until=None):
        """Debits less credits."""
        return sum(x["debit"] - x["credit"] for e in self.events if until is None or e["date"] <= until for x in e["entries"] if x["account"] == account)

    def party(self, name):
        return next((p for p in self.parties.values() if plain(p["name"]) == plain(name)), None)


def entry(account, debit=0, credit=0, **more):
    return {"account": account, "debit": debit, "credit": credit, **more}


def check_entries(entries):
    if any(x["debit"] < 0 or x["credit"] < 0 or (x["debit"] and x["credit"]) for x in entries):
        raise Bad("仕訳の金額が正しくありません")
    if sum(x["debit"] for x in entries) != sum(x["credit"] for x in entries):
        raise Bad("仕訳の貸借が合いません")


# ---------------------------------------------------------------- amounts

def totals(items):
    """An invoice's sums: the tax is rounded down once per rate, never per item (消費税法基本通達 1-8-15)."""
    per = {}
    for i in items:
        per[i["rate"]] = per.get(i["rate"], 0) + i["amount"]
    rates = [{"rate": r, "net": n, "tax": n * r // 100} for r, n in sorted(per.items(), reverse=True)]
    net = sum(r["net"] for r in rates)
    return {"subtotal": net, "rates": rates, "tax": sum(r["tax"] for r in rates), "total": net + sum(r["tax"] for r in rates)}


def withholding(net):
    """源泉徴収 on a fee shown apart from its consumption tax (国税庁 No.2795)."""
    if net <= 1_000_000:
        return net * 1021 // 10000
    return (net - 1_000_000) * 2042 // 10000 + 102_100


# ---------------------------------------------------------------- slips

FIELDS = {
    "party": ("name", "kana", "honorific", "address", "email", "registration_number", "withholding", "pay_months", "pay_day"),
    "lead": ("name", "need", "next_action", "next_date", "date"),
    "quote": ("party", "title", "items", "date", "delivery", "terms", "lead"),
    "order": ("quote", "date", "reference"),
    "invoice": ("quote", "party", "title", "items", "delivered_on", "date"),
    "bill": ("party", "number", "date", "due", "total", "lines", "registration_number", "account"),
    "expense": ("date", "payee", "total", "lines", "registration_number", "paid_by"),
}
ACCOUNT = ("bank_code", "bank_name", "branch_code", "branch_name", "type", "number", "holder_kana")


class Taker:
    """One accepted slip file, made into events. Every rule a slip has to pass is here; the
    first one it breaks refuses the whole file."""

    def __init__(self, ledger, profile, tax, source_text, today):
        self.l, self.p, self.tax, self.today = ledger, profile, tax, today
        self.text = source_text
        self.numbers = numbers_in(source_text) if source_text is not None else None
        self.dates = dates_in(source_text) if source_text is not None else None
        self.events, self.notes, self.asks, self.derived = [], [], [], {}
        self.parties = {}

    # -- what the source says

    def said(self, n, what):
        if self.numbers is not None and n not in self.numbers:
            raise Bad(f"{what} {n:,} が元の書類にありません（読み違いか、計算した値です）")

    def date(self, slip, key, required=True):
        v = slip.get(key)
        if v is None:
            if required:
                raise Bad(f"{key} がありません")
            return None
        d = day(v, key)
        if self.dates is not None and not date_said(d, self.dates):
            why = self.derived.get(key)
            if not why:
                raise Bad(f"{key} {v} が元の書類にありません。書類から導いた日付なら derived.{key} に理由を書きます")
            self.notes.append(f"{key} {v} は書類から導いた日付です: {why}")
        return d

    def new_id(self, prefix, date):
        return self.l.next_id(prefix, date, [e["id"] for e in self.events if e.get("id")])

    def known_party(self, name):
        return next((x for x in self.parties.values() if plain(x["name"]) == plain(name)), None) or self.l.party(name)

    def find_party(self, name):
        name = line(name, "party", 100)
        p = self.known_party(name)
        if p is None:
            raise Bad(f"取引先 {name} は台帳にありません。同じ伝票ファイルの先頭に party の伝票を足してください")
        return p

    def items(self, slip, on):
        rows = slip.get("items")
        if not isinstance(rows, list) or not 1 <= len(rows) <= MAX_ITEMS:
            raise Bad(f"items は 1〜{MAX_ITEMS} 行です")
        out = []
        for r in rows:
            known(r, ("name", "qty", "unit", "unit_price", "rate"), "items")
            name = line(r.get("name"), "品目", 100)
            qty, price = whole(r.get("qty"), "qty", 1, 1_000_000), whole(r.get("unit_price"), "unit_price")
            if self.p.prices.get(name) != price:
                self.said(price, f"{name} の単価")
            if qty != 1:
                self.said(qty, f"{name} の数量")
            rate = whole(r.get("rate"), "rate", 0, 100)
            if not self.tax.rate_ok(rate, on):
                raise Bad(f"{name}: 税率 {rate}% は {on} の取引では使えません")
            out.append({"name": name, "qty": qty, "unit": line(r.get("unit"), "unit", 10, True), "unit_price": price, "rate": rate, "amount": qty * price})
        whole(sum(i["amount"] for i in out), "合計", 1)
        return out

    def take(self, doc):
        known(doc, ("schema", "source", "slips", "questions"), "伝票ファイル")
        if doc.get("schema") != SLIP:
            raise Bad(f"schema は {SLIP} です")
        slips, questions = doc.get("slips"), doc.get("questions", [])
        if not isinstance(slips, list) or not isinstance(questions, list) or len(slips) > MAX_SLIPS or len(questions) > 20:
            raise Bad(f"slips は {MAX_SLIPS} 件まで、questions は 20 件までの並びです")
        if not slips and not questions:
            raise Bad("slips も questions もありません")
        for s in slips:
            kind = s.get("kind") if isinstance(s, dict) else None
            if kind not in KINDS:
                raise Bad(f"kind は {'・'.join(KINDS)} のどれかです（{kind!r}）")
            known(s, FIELDS[kind] + ("kind", "derived"), kind)
            d = s.get("derived", {})
            if not isinstance(d, dict):
                raise Bad("derived は {項目: 理由} です")
            self.derived = {k: line(v, f"derived.{k}", 200) for k, v in d.items()}
            try:
                getattr(self, kind)(s)
            except Bad as e:
                raise Bad(f"{kind}: {e}") from None
        return self.asks + [line(q, "questions", 500) for q in questions]

    # -- one kind each

    def party(self, s):
        d = {"name": line(s.get("name"), "name", 100)}
        if self.text is not None and plain(d["name"]) not in plain(self.text):
            raise Bad(f"取引先の名前 {d['name']} が元の書類にありません")
        # A name the ledger knows is that party: what the slip says is added to it.
        old = self.known_party(d["name"])
        key = d["key"] = old["key"] if old else f"p{len(self.l.parties) + sum(k not in self.l.parties for k in self.parties) + 1:03d}"
        if old:
            d["name"] = old["name"]
        for k, n in (("kana", 100), ("honorific", 10), ("address", 200), ("email", 200)):
            if s.get(k):
                d[k] = line(s[k], k, n)
        if d.get("email"):
            before = (old or {}).get("email")
            if d["email"] != before and self.text is not None and d["email"].lower() not in unicodedata.normalize("NFKC", self.text).lower():
                raise Bad(f"メールアドレス {d['email']} が元の書類にありません")
            if before and d["email"].lower() != before.lower():
                self.asks.append(f"{d['name']} のメールアドレスが {before} から {d['email']} に変わりました。前から知っている連絡先で確かめましたか？")
        if s.get("registration_number"):
            d["registration_number"] = self.registration(s["registration_number"])
        if "withholding" in s:
            if not isinstance(s["withholding"], bool):
                raise Bad("withholding は true か false です")
            d["withholding"] = s["withholding"]
        for k, high in (("pay_months", 6), ("pay_day", 31)):
            if k in s:
                d[k] = whole(s[k], k, 0 if k == "pay_months" else 1, high)
        self.parties[key] = {**(old or {}), **d}
        self.events.append({"kind": "party", "date": str(self.today), "data": d})

    def registration(self, value):
        value = line(value, "registration_number", 14)
        if not REGISTRATION.match(value):
            raise Bad("登録番号は T と数字13桁です")
        if self.text is not None and value[1:] not in re.sub(r"[\s-]", "", unicodedata.normalize("NFKC", self.text)):
            raise Bad(f"登録番号 {value} が元の書類にありません")
        return value

    def lead(self, s):
        on = self.date(s, "date", False) or self.today
        d = {"name": line(s.get("name"), "name", 100), "need": line(s.get("need"), "need", 300),
             "next_action": line(s.get("next_action"), "next_action", 200), "next_date": str(day(s.get("next_date"), "next_date"))}
        self.events.append({"kind": "lead", "id": self.new_id("L", on), "date": str(on), "data": d})

    def quote(self, s):
        p, on = self.find_party(s.get("party")), self.date(s, "date", False) or self.today
        items = self.items(s, on)
        lead = s.get("lead")
        if lead is not None and self.l.leads.get(lead, {}).get("state") != "open":
            raise Bad(f"引き合い {lead} は台帳にないか、もう終わっています")
        d = {"party": p["key"], "title": line(s.get("title"), "title", 100), "items": items, **totals(items),
             "valid_until": str(on + dt.timedelta(days=self.p.quote_days)), "delivery": line(s.get("delivery"), "delivery", 100, True),
             "terms": line(s.get("terms"), "terms", 300, True), "lead": lead}
        self.events.append({"kind": "quote", "id": self.new_id("Q", on), "date": str(on), "data": d})

    def open_quote(self, ref, states):
        q = self.l.quotes.get(ref)
        if q is None:
            raise Bad(f"見積 {ref} は台帳にありません")
        if q["state"] not in states:
            raise Bad(f"見積 {ref} はいま {STATE[q['state']]} です")
        return q

    def order(self, s):
        q, on = self.open_quote(s.get("quote"), ("sent",)), self.date(s, "date")
        if on > day(q["valid_until"]):
            self.notes.append(f"{q['id']} は有効期限（{q['valid_until']}）を過ぎてからの受注です")
        self.events.append({"kind": "order", "date": str(on), "data": {"quote": q["id"], "reference": line(s.get("reference"), "reference", 100, True)}})

    def invoice(self, s):
        delivered = self.date(s, "delivered_on")
        on = self.date(s, "date", False) or max(self.today, delivered)
        if on < delivered:
            raise Bad("請求日が納品日より前です")
        q = None
        if s.get("quote"):
            q = self.open_quote(s["quote"], ("ordered",))
            p = self.l.parties[q["party"]]
            title = line(s.get("title"), "title", 100, True) or q["title"]
            items = self.items(s, delivered) if s.get("items") else q["items"]
            if any(not self.tax.rate_ok(i["rate"], delivered) for i in items):
                raise Bad("見積の税率が納品日の税率と違います。items を書いてください")
        else:
            p, title, items = self.find_party(s.get("party")), line(s.get("title"), "title", 100), self.items(s, delivered)
        t = totals(items)
        if q:
            already = q["invoiced"] + sum(e["data"]["subtotal"] for e in self.events if e["kind"] == "invoice" and e["data"].get("quote") == q["id"])
            if already + t["subtotal"] > q["subtotal"]:
                raise Bad(f"{q['id']} の見積額（税抜 {q['subtotal']:,}）を超える請求です（請求済み {already:,}）")
        months, pay_day = p.get("pay_months", self.p.terms["pay_months"]), p.get("pay_day", self.p.terms["pay_day"])
        due = add_months(month_end(delivered), months, pay_day)
        if due < on:
            due = month_end(on)
        if (due - delivered).days > 60:
            self.notes.append(f"支払期限 {due} が受領から60日を超えます。フリーランス法の60日以内の決まりに触れないか、相手と確かめてください")
        held = withholding(t["subtotal"]) if p.get("withholding") else 0
        if not self.p.registered(delivered):
            self.notes.append("適格請求書発行事業者の登録前の取引なので、適格請求書にはなりません")
        ident = self.new_id("INV", on)
        d = {"party": p["key"], "title": title, "items": items, **t, "quote": q["id"] if q else None, "delivered_on": str(delivered),
             "due": str(due), "withheld": held, "receivable": t["total"] - held, "qualified": self.p.registered(delivered)}
        # The sale belongs to the day it was delivered, whatever day the invoice is written.
        entries = [entry(RECEIVABLE, debit=t["total"])]
        entries += [entry(SALES, credit=r["net"] + r["tax"], rate=r["rate"]) for r in t["rates"]]
        self.events.append({"kind": "invoice", "id": ident, "date": str(delivered), "data": {**d, "issued_on": str(on)}, "entries": entries})

    def lines(self, s, on, total):
        rows = s.get("lines")
        if not isinstance(rows, list) or not 1 <= len(rows) <= MAX_ITEMS:
            raise Bad(f"lines は 1〜{MAX_ITEMS} 行です")
        out = []
        for r in rows:
            known(r, ("account", "amount", "rate", "memo", "qty"), "lines")
            account = r.get("account")
            if account not in self.p.expenses():
                raise Bad(f"科目 {account!r} はありません。使えるのは {'・'.join(self.p.expenses())}")
            rate = whole(r.get("rate"), "rate", 0, 100)
            if not self.tax.rate_ok(rate, on):
                raise Bad(f"税率 {rate}% は {on} の取引では使えません")
            if rate == 8 and any(c["rate"] == 1 for c in self.tax.d["consumption"] if day(c["from"]) <= on <= day(c.get("until", "9999-12-31"))):
                self.notes.append(f"{on} は飲食料品の税率が 1% の期間です。8% でよいのは定期購読の新聞などだけです")
            out.append({"account": account, "amount": whole(r.get("amount"), "amount", 1), "rate": rate, "memo": line(r.get("memo"), "memo", 200), "qty": whole(r.get("qty", 1), "qty", 1, 100_000)})
        if sum(x["amount"] for x in out) != total:
            raise Bad(f"明細の合計 {sum(x['amount'] for x in out):,} が total {total:,} と合いません（明細は税込で書きます）")
        return out

    def cost_entries(self, lines, on, qualified):
        """The debit side: the business share is the cost, the rest is the owner's; what was
        bought before opening is 開業費; a tool of 100,000 yen or more is an asset."""
        out = []
        small = self.tax.d["small_asset"]
        limit = next((r["below"] for r in small["limits"] if day(r["from"]) <= on <= day(r["until"])), 100_000)
        for x in lines:
            share = self.p.business_share.get(x["account"], 100)
            mine = x["amount"] * share // 100
            tag = {"rate": x["rate"], "qualified": qualified, "memo": x["memo"], "gross": x["amount"]}
            each = x["amount"] // x["qty"]
            account = x["account"]
            if account in ("消耗品費", "修繕費") and each >= 100_000:
                if self.p.blue and each < limit and on >= self.p.opening and account == "消耗品費":
                    used = self.small_used(on.year)
                    if used + mine <= small["yearly"]:
                        account, tag["special"] = DEPRECIATION, "少額減価償却資産の特例（措法28の2）"
                        self.notes.append(f"{x['memo']}（{yen(x['amount'])}）は少額減価償却資産の特例で全額を経費にしました。決算書の減価償却の欄に書きます")
                if account != DEPRECIATION:
                    account = TOOLS
                    self.notes.append(f"{x['memo']}（{yen(x['amount'])}）は固定資産に入れました。年末に減価償却の仕訳が要ります")
            elif on < self.p.opening:
                account = OPENING
                self.notes.append(f"{x['memo']} は開業日より前なので開業費（繰延資産）に入れました")
            if mine:
                out.append(entry(account, debit=mine, **tag))
            if x["amount"] - mine:
                out.append(entry(OWNER_OUT, debit=x["amount"] - mine, memo=f"{x['memo']}（家事分 {100 - share}%）"))
        return out

    def small_used(self, year):
        every = [e for e in self.l.events if e.get("id") not in self.l.voided and e["kind"] != "void"] + self.events
        return sum(x["debit"] for e in every if e["date"].startswith(str(year)) for x in e.get("entries", []) if x.get("special"))

    def bill(self, s):
        p, on = self.find_party(s.get("party")), self.date(s, "date")
        total = whole(s.get("total"), "total", 1)
        self.said(total, "合計")
        number = line(s.get("number"), "number", 50, True)
        for b in list(self.l.bills.values()) + [{**e["data"], "id": e["id"], "date": e["date"]} for e in self.events if e["kind"] == "bill"]:
            if b["party"] == p["key"] and ((number and b["number"] == number) or (b["total"] == total and b["date"] == str(on))):
                raise Bad(f"同じ請求書がもう {b['id']} にあります（{p['name']} {number or on} {total:,}）")
        lines = self.lines(s, on, total)
        reg = self.registration(s["registration_number"]) if s.get("registration_number") else None
        due = self.date(s, "due", False)
        if due is None:
            due = month_end(add_months(on, 1, 1))
            self.notes.append(f"支払期限が書類に無いので翌月末（{due}）としました")
        account = self.account(s["account"]) if s.get("account") else None
        credit = PAYABLE if all(x["account"] in ("仕入高", "外注工賃") for x in lines) else UNPAID
        entries = self.cost_entries(lines, on, bool(reg)) + [entry(credit, credit=total)]
        self.events.append({"kind": "bill", "id": self.new_id("B", on), "date": str(on), "entries": entries,
                            "data": {"party": p["key"], "number": number, "due": str(due), "total": total, "lines": lines, "registration_number": reg, "account": account, "credit": credit, "by": "transfer"}})

    def account(self, a):
        known(a, ACCOUNT, "account")
        out = {k: line(a.get(k), k, 30, k in ("bank_name", "branch_name")) for k in ACCOUNT}
        for k, n in (("bank_code", 4), ("branch_code", 3), ("number", 7)):
            if not re.match(rf"\d{{{n}}}\Z", out[k]):
                raise Bad(f"口座の {k} は数字{n}桁です（{out[k]}）")
            if self.text is not None and out[k].lstrip("0") not in unicodedata.normalize("NFKC", self.text):
                raise Bad(f"口座の {k} {out[k]} が元の書類にありません")
        if out["type"] not in ("普通", "当座"):
            raise Bad("口座の type は 普通 か 当座 です")
        out["holder_kana"] = zengin(out["holder_kana"])
        return out

    def expense(self, s):
        on, total = self.date(s, "date"), whole(s.get("total"), "total", 1)
        if on > self.today:
            raise Bad(f"日付 {on} が今日より先です")
        self.said(total, "合計")
        payee = line(s.get("payee"), "payee", 100)
        for e in self.l.events + self.events:
            if e["kind"] == "expense" and e["id"] not in self.l.voided and (e["date"], e["data"]["payee"], e["data"]["total"]) == (str(on), payee, total):
                raise Bad(f"同じ日・同じ店・同じ金額の経費がもう {e['id']} にあります。別の買い物なら payee に時刻や伝票番号を足してください")
        by = s.get("paid_by")
        if by not in ("owner", "card", "bank"):
            raise Bad("paid_by は owner（自分のお金）・card（事業用カード）・bank（事業用口座から引き落とし）のどれかです")
        lines = self.lines(s, on, total)
        reg = self.registration(s["registration_number"]) if s.get("registration_number") else None
        ident = self.new_id("E", on)
        entries = self.cost_entries(lines, on, bool(reg)) + [entry(OWNER_IN if by == "owner" else UNPAID, credit=total)]
        d = {"payee": payee, "total": total, "lines": lines, "registration_number": reg, "paid_by": by}
        self.events.append({"kind": "expense", "id": ident, "date": str(on), "data": d, "entries": entries})


STATE = {"sent": "返事待ち", "ordered": "受注済み", "lost": "失注", "quoted": "見積済み", "open": "対応中",
         "asked": "承認待ち", "approved": "承認済み", "written": "振込データ作成済み", "done": "支払い済み", "cancelled": "取り消し"}


# ---------------------------------------------------------------- the bank's text

KANA = str.maketrans({"ァ": "ア", "ィ": "イ", "ゥ": "ウ", "ェ": "エ", "ォ": "オ", "ッ": "ツ", "ャ": "ヤ", "ュ": "ユ", "ョ": "ヨ", "ー": "-", "‐": "-", "−": "-", "、": ".", "・": "."})
HALF = {}
for _c in range(0xFF66, 0xFF9E):
    HALF.setdefault(unicodedata.normalize("NFKC", chr(_c)), chr(_c))


def zengin(text):
    """A name as a transfer record writes it: half-width kana, capitals, digits, a few signs."""
    t = unicodedata.normalize("NFKC", text)
    t = "".join(chr(ord(c) + 0x60) if "ぁ" <= c <= "ゖ" else c for c in t).translate(KANA).upper()
    out = []
    for c in unicodedata.normalize("NFD", t):
        c = {"\u3099": "ﾞ", "\u309a": "ﾟ"}.get(c, HALF.get(c, c))
        if not (c in " ().-/ﾞﾟ" or "0" <= c <= "9" or "A" <= c <= "Z" or 0xFF66 <= ord(c) <= 0xFF9D):
            raise Bad(f"振込に使えない文字があります: {c!r}（カナで書いてください: {text}）")
        out.append(c)
    return "".join(out)
