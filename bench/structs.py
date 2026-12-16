class Vec2:
    __slots__ = ("x", "y")
    def __init__(self, x, y):
        self.x = x
        self.y = y
    def add(self, o):
        return Vec2(self.x + o.x, self.y + o.y)
    def scale(self, k):
        return Vec2(self.x * k, self.y * k)
    def len2(self):
        return self.x * self.x + self.y * self.y
p = Vec2(0.0, 0.0)
v = Vec2(0.5, -0.25)
acc = 0.0
for i in range(0, 1000000):
    p = p.add(v.scale(0.001))
    acc += p.len2()
print(f"{acc:.3f}")
