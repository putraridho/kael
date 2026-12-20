from ledger.accounts import Account
from ledger.money import parse_amount


def test_parse_plain():
    assert parse_amount("12.50") == 1250


def test_deposit():
    a = Account("a")
    a.deposit(500)
    assert a.balance == 500
