total = 0
i = 0
while i < 10000000:
    if i % 7 == 3:
        total += i * 2
    else:
        total -= 1
    i += 1
print(total)
