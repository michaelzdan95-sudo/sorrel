#!/bin/bash
# Times each benchmark in Tarn and in Python (best of 10 runs), after
# checking that both print the same thing.
#
#   bench/run.sh                    # all of them, with target/release/tarn
#   bench/run.sh path/to/tarn fib   # one, with another build
set -e
D=$(cd "$(dirname "$0")" && pwd)
T=${1:-$D/../target/release/tarn}
shift || true
B=${@:-fizz fib loop lists words structs}
best() {
  local best=999999
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    local s=$(date +%s%N)
    "$@" > /dev/null
    local e=$(date +%s%N)
    local d=$(( (e - s) / 1000000 ))
    [ $d -lt $best ] && best=$d
  done
  echo $best
}
for b in $B; do
  if [ "$("$T" "$D/$b.tn" | md5sum)" != "$(python3 "$D/$b.py" | md5sum)" ]; then
    echo "$b: Tarn and Python print different things"; exit 1
  fi
  t=$(best "$T" "$D/$b.tn"); p=$(best python3 "$D/$b.py")
  printf "%-8s tarn %5s ms   python %5s ms   python/tarn %s\n" $b $t $p $(awk "BEGIN { printf \"%.2f\", $p / $t }")
done
