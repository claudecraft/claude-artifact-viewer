# Caching comparison

Three strategies, measured against the same replayed traffic (24h, 1.2M reads).

## Read latency

| Strategy | p50 | p99 | Notes |
|---|---|---|---|
| Write-through | 4ms | 31ms | Best tail latency; every write pays for it |
| Write-behind | 3ms | 240ms | Fast until a flush lands mid-request |
| No cache | 19ms | 44ms | Predictable, and predictably slow |

## Write cost

Write-through adds roughly 6ms to every write. Over the same window that is
about 40 minutes of aggregate latency — paid so the read path never sees it.

## Recommendation

Write-through. The p99 is the number users feel, and write volume here is a
twentieth of read volume.

## What this doesn't cover

Cache invalidation on schema change, which is the awkward part and wants its
own pass.
