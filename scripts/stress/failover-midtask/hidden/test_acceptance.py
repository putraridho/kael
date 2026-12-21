import pytest

from ledger.accounts import Account, InsufficientFunds, transfer
from ledger.csvio import load_accounts
from ledger.money import format_cents, parse_amount
from ledger.report import summary


@pytest.mark.parametrize("text,cents", [("12.50", 1250), ("$1,234.50", 123450), ("-3", -300), ("(12.00)", -1200), (" 7 ", 700)])
def test_parse(text, cents):
    assert parse_amount(text) == cents


@pytest.mark.parametrize("text", ["", "12.345", "abc", "1.2.3"])
def test_parse_rejects(text):
    with pytest.raises(ValueError):
        parse_amount(text)


def test_format():
    assert format_cents(123405) == "$1,234.05"
    assert format_cents(-5) == "-$0.05"
    assert format_cents(0) == "$0.00"


def test_withdraw_guard():
    a = Account("a", 100)
    with pytest.raises(InsufficientFunds):
        a.withdraw(101)
    assert a.balance == 100
    assert issubclass(InsufficientFunds, ValueError)
    for bad in (0, -1):
        with pytest.raises(ValueError):
            a.deposit(bad)
        with pytest.raises(ValueError):
            a.withdraw(bad)


def test_history_and_transfer():
    a, b = Account("a", 0), Account("b", 0)
    a.deposit(500)
    transfer(a, b, 200)
    assert a.history == [("deposit", 500), ("withdraw", 200)]
    assert b.history == [("deposit", 200)]
    with pytest.raises(InsufficientFunds):
        transfer(a, b, 1000)
    assert (a.balance, b.balance) == (300, 200)
    assert len(a.history) == 2 and len(b.history) == 1


def test_summary():
    accts = [Account("b", 100), Account("a", 100), Account("c", 123405)]
    assert summary(accts) == "c: $1,234.05\na: $1.00\nb: $1.00\nTotal: $1,236.05"


def test_csv(tmp_path):
    p = tmp_path / "a.csv"
    p.write_text("# header\n alice , $1000.00\n\nbob,5\nalice,(2.50)\n")
    got = load_accounts(p)
    assert [(x.name, x.balance) for x in got] == [("alice", 99750), ("bob", 500)]
