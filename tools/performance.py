"""Fail verification on missing samples or a missed release target."""
from pathlib import Path
import re
import statistics
import sys

for path in map(Path, sys.argv[1:]):
    log = path.read_text()
    opens = list(map(float, re.findall(r'^fixture=100\.pdf usable_after_paint_ms=([\d.]+)', log, re.M)))
    assert len(opens) >= 6, (path, opens)
    warm = opens[1:6]
    times = re.findall(r'^after_paint_proxy_n=(\d+) p95_ms=([\d.]+)', log, re.M)
    assert len(times) == 1 and int(times[0][0]) >= 100, (path, times)
    p95 = float(times[0][1])
    phases = re.findall(r'^phase=(\w+) heartbeat_max_ms=(\d+) cache_high_water_bytes=(\d+)', log, re.M)
    assert {p for p, _, _ in phases} == {'start','invoice','phone','cycles','fonts'}, path
    beat = max(int(b) for _, b, _ in phases)
    cache = max(int(c) for _, _, c in phases)
    print(f'{path} first={opens[0]} warm_median={statistics.median(warm)} warm_worst={max(warm)} '
          f'p95={p95} heartbeat_max={beat} cache_bytes={cache}', flush=True)
    assert max(warm) <= 2000 and p95 < 50 and beat <= 150 and cache <= 256 * 2**20, path
