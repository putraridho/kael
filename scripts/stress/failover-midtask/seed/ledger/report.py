def summary(accounts):
    lines = []
    for account in accounts:
        lines.append(f"{account.name}: {account.balance}")
    return "\n".join(lines)
