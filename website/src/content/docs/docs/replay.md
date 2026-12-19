---
title: Replay
description: Send captured statements to a database again and compare the timings, for example before and after a migration.
---

_Added in 0.6.0._

**Replay** sends statements from the [query log](/docs/query-log/) to a database again and compares each query shape's time with the captured time. Use it to check an index or a migration against real traffic before it reaches production.

![The Replay view with a request tag filter, the target login, and a result where three query shapes run about 25 times faster after two new indexes](../../../assets/screenshots/replay/replay.png)

## Pick what to replay

Open **Replay** in the sidebar, or choose **Replay** in the query log toolbar to start from the log's current filter. Under **What to replay**, pick:

- **Captured on**: the listener the statements came through.
- **Connection**, **From** and **To**, **Text contains** and **Request tag**, to narrow the statements. Leave a field empty to take all.

The view counts the statements that match, how many connections they came from, and how many it will skip. A run takes up to 50,000 statements. When more match, it takes the latest.

## Pick the target

Under **Target**, pick a listener whose upstream database receives the statements. It has to use the same engine as the captured listener. Type the user, database and password to log in with. The password is used for this run only and is never saved.

**Pace** sets how statements are sent:

- **Keep the original gaps** waits between statements as long as the app did.
- **As fast as possible** sends each statement as soon as the one before it returns.

Each captured connection gets its own session on the target, up to 32 at once, and its statements run in the order they were captured. Bound parameters are written into the statement as values. On MySQL and MariaDB, numbers are sent without quotes, so a value after `LIMIT` or a numeric comparison works as it did in the app.

## Reads only by default

Replay never writes to your database unless you ask it to.

- Statements that could change data are skipped.
- Every session is read only, so the database refuses a write that slips through, such as a function called from a `SELECT` that writes.
- Each statement stops after 60 seconds.

Tick **This target is disposable: also run statements that write** to run writes too. They run for real and are not rolled back, so only use this on a copy of the data you can throw away.

## Skipped statements

Some statements can't be replayed as captured. Replay skips them and counts them per query shape:

| Reason | Why |
| --- | --- |
| A value was masked when it was captured | [Masking](/docs/settings/#capture-and-masking) replaced a value with `***`, so the original is gone. |
| Parameters were not captured | The listener keeps statements only, so `$1` or `?` has no value. See [Capture levels](/docs/listeners/#capture-levels). |
| Writes data, and the target is not disposable | See above. |
| COPY or LOAD DATA streams data that was not captured | The data sent with `COPY` or `LOAD DATA LOCAL` is not in the log. |

## Read the result

Choose **Replay** to start. A bar shows the progress, and **Stop** ends the run early. When it ends, the result lists each query shape with:

- **Calls** replayed.
- **Before** and **After**: the mean time per call when captured and when replayed.
- **Change** in percent. Shapes that got at least 10% faster are green, and 10% slower are red.
- **Errors** before and after. Hover the number to see the first new error.
- **Row counts differ**: calls that returned a different number of rows than when captured.

A **Skipped** table lists each shape that was skipped and why.

Captured times include the network between your app and the database, and the database may have been busier or quieter then. For a fair check of a change, replay the same statements twice against the same database: once before the change, once after. The [CLI](/docs/ci-mode/#replay) does this with `--compare`.

## One replay at a time

QueryTap runs one replay at a time. Leaving the view does not stop it.

In [Remote mode](/docs/remote-mode/), operators and admins can run replay on the server. Viewers don't see it, because results show statements and errors without masking. The server runs one replay at a time for everyone, the view shows who started the last run and on which target, and each run is in the [audit log](/docs/server/#audit-log).
