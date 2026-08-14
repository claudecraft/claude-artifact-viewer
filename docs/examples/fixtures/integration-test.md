# Integration test run

**Result:** 47 passed, 2 skipped, 0 failed — 3m 12s

The two skips are the S3 round-trip cases, which need credentials the CI runner
deliberately doesn't hold.

## Slowest cases

| Case | Time | Note |
|---|---|---|
| `checkout_end_to_end` | 41.2s | Dominated by fixture setup, not assertions |
| `report_export_pdf` | 18.9s | Headless render |
| `bulk_import_10k` | 12.4s | Latency is in the parser, not the database |

## Next

Split `checkout_end_to_end` so the fixture cost is paid once per class rather
than once per case.
