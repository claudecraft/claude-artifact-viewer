# Request flow

How a read travels once the cache is in front of it.

```mermaid
flowchart LR
    C[Client] --> E[Edge]
    E --> K{In cache?}
    K -- hit --> R[Return cached]
    K -- miss --> A[App server]
    A --> D[(Database)]
    D --> W[Write to cache]
    W --> R
    R --> C
```

The miss path is the one that sets tail latency: everything below the decision
node runs only when the cache has nothing to say.

## Failure behaviour

If the cache is unreachable the edge falls through to the app server rather
than erroring. Slower, still correct.
