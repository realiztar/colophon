#!/usr/bin/env python3
"""Check Connect and the backing schema. Local runs may sample concurrent latency."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import time
from urllib.parse import urlsplit
from urllib.request import urlopen


def check(base):
    start = time.monotonic()
    with urlopen(base + "/v1/health", timeout=10) as response:
        if response.status != 200 or json.loads(response.read(256)) != "ready":
            raise ValueError("Unexpected response from Connect")
    return (time.monotonic() - start) * 1000


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base")
    parser.add_argument("--local-sample", action="store_true", help="100 checks with 4 local clients")
    args = parser.parse_args()
    url = urlsplit(args.base)
    local = url.hostname in ("localhost", "127.0.0.1", "::1")
    if not local and (url.scheme != "https" or args.local_sample):
        parser.error("Use HTTPS. Concurrent checks are only available on loopback.")
    base = args.base.rstrip("/")
    if args.local_sample:
        with ThreadPoolExecutor(4) as pool:
            times = sorted(pool.map(check, [base] * 100))
        print(f"100/100 ready, p50 {times[49]:.1f} ms, p95 {times[94]:.1f} ms")
    else:
        print(f"Ready in {check(base):.1f} ms")
