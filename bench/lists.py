xs = []
for i in range(0, 1000000):
    xs.append((i * 7919) % 1000003)
xs.sort()
s = 0
for x in xs:
    if x % 2 == 0:
        s += x
evens = [x // 3 for x in filter(lambda x: x % 3 == 0, xs)]
print(s, len(evens), xs[500000])
