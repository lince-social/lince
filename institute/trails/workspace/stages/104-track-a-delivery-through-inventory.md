# Stage 104 backend handoff

Branch `stage-104`, implementation `b3c1112e7`. Runtime acceptance is pending CI.

## Backend entry points

- `nucleus::inventory::Operation` carries the request, source evidence, effective UTC microseconds, lot identity, unit, scale and accepted minor units. Production splits a single input lot into a new lot of the same resource and process loss, using an exact rational yield. For fractional minor units it records the rounding transfer explicitly and awards the indivisible unit by largest remainder.
- `Engine::accept_inventory` takes the authenticated Actor and origin Cell separately from the operation body. The Actor must own the stock and hold the appropriate standing and access to the resource and evidence Records. The engine publishes through the existing general query change channel after commit. `Engine::inventory_quantity` supplies the quantity-only owner projection.
- `store::inventory` writes all postings, receipts, running balances and origin links in one immediate SQLite transaction. The request index is owner scoped. `as_of` accepts inclusive effective and learned times. It uses a safe checkpoint every 256 account entries and paginates the tail. Out-of-order effective dates can force reads from an older checkpoint.
- The Cell uses `offline::install` for a verified grant, `reserve` to atomically debit the grant and enqueue a request, and `pending` to reconnect. After authoritative acceptance or an exact replay, `acknowledge` closes that queue item. The caller owns transport authentication and must supply the verified origin Cell. The wallet is intended for one persistent copy per Cell.
- `origins` returns the owner-scoped producing and supplier receipt chain. A supplied lot price records currency, scale and a rational price per minor quantity. `LotPrice::value` returns an exact cost fraction. The owner still chooses any default cross-lot valuation policy under D13.10.

## CI replay

Run in the standard scratch HOME/XDG environment with Cargo build output under the repository target directory.

```sh
cargo test --locked -p store --test inventory
cargo test --locked -p store --test inventory million_postings -- --ignored --nocapture
```

The file-backed race should accept one of two reservations of 61 from a receipt of 100. At yield 4/5 the batch contains 49 and loss contains 12. Delivery of 7 against 20 reserved leaves 13 reserved even after retry. The late correction changes the effective-day-one balance from 100 to 97 at its learned time. The offline test reserves 4 of an allotted 5 and reconnects twice, leaving 1 in that Cell's share. The namespace and overflow fixture covers distinct owners using identical lot and request IDs and a balance wider than SQLite INTEGER. The isolated measurement writes 500,000 accepted receipts producing one million postings, verifies the row count, and prints total commit time and indexed balance-read time.

Static checks passed for Rust formatting, whitespace and SQLite preparation of all 25 inventory statements on the new migration. No Rust compilation, runtime fixture or benchmark was run. Native forms, the 016 field-policy integration, external transport wiring and end-to-end publication timings remain for the acceptance join. SQL migration 0049 includes its required checksum. If another branch lands 0049 first, renumber this migration and update its checksum entry before landing.
