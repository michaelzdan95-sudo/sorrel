counts = {}
words = ["apple", "banana", "cherry", "date", "elder", "fig", "grape"]
for i in range(0, 500000):
    w = words[i % 7] + f"{i % 100}"
    counts[w] = counts.get(w, 0) + 1
parts = []
for i in range(0, 200000):
    parts.append(f"x{i}")
joined = ",".join(parts)
print(len(counts), counts["apple0"], len(joined))
