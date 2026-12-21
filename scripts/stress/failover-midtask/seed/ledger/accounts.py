class Account:
    def __init__(self, name, balance=0):
        self.name = name
        self.balance = balance

    def deposit(self, cents):
        self.balance += cents

    def withdraw(self, cents):
        self.balance -= cents
