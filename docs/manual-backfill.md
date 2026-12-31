# Manual backfill

## Check for gaps

```sql
SELECT id, started_at, status, articles_seen, articles_new,
       actions_upserted, llm_calls, details - 'processed_urls' AS metrics, error
FROM fetch_runs
WHERE details->>'source' IS DISTINCT FROM 'manual_backfill'
ORDER BY id DESC LIMIT 10;
```

Zero inserts can mean a quiet day. Check triage and extraction failures, rejected candidates and duplicate counts. Compare results against named outlets in local reports, especially lists below the headline.

## Review the evidence

- Use the scope and fields in [the extraction prompt](../src/prompts/system.txt). Check each date against the article. Skip uncertain dates and distinguish permission to reopen from actual reopening.
- Record each named outlet with a confirmed action. Leave violations empty if the report gives only group findings.
- Compare with existing rows for the same city and nearby dates, including spelling variants. Check the branch and search for older coverage of the same order. SQL constraints cannot resolve aliases.
- Use the codes in [models.rs](../src/models.rs) and the checks in [validation.rs](../src/validation.rs). Keep the original source URL and publication timestamp.

## Preview the transaction

Use a local SQL file. Replace the example values with reviewed evidence. Add more tuples inside VALUES for additional records. Double embedded single quotes.

```sql
BEGIN;
WITH candidates(establishment, area, city, outlet_type, action_type,
                action_date, violations, details, source_url,
                source_publisher, source_headline, published_at) AS (
  VALUES ('Example Cafe', 'Example Area', 'Mumbai', 'restaurant',
          'licence_suspension', DATE '2026-12-21', ARRAY[]::text[],
          'The FDA suspended the licence without publishing individual findings.',
          'https://example.invalid/article', 'Example', 'Example headline',
          TIMESTAMPTZ '2026-12-22 20:55+05:30')
), added AS (
  INSERT INTO actions (establishment, area, city, outlet_type, action_type,
                       action_date, violations, details, source_url,
                       source_publisher, source_headline, published_at)
  SELECT * FROM candidates
  ON CONFLICT DO NOTHING
  RETURNING id, establishment, action_date
)
INSERT INTO fetch_runs (status, articles_seen, articles_new, actions_upserted,
                        llm_calls, details, finished_at)
SELECT 'ok', 0, 0, count(*), 0,
       jsonb_build_object('source', 'manual_backfill',
                          'rows_attempted', (SELECT count(*) FROM candidates),
                          'rows_inserted', count(*),
                          'inserted', jsonb_agg(added)), now()
FROM added
RETURNING details;
ROLLBACK;
```

Run with the authenticated Neon CLI and the intended project and branch.

```bash
neon psql "$BRANCH" --project-id "$PROJECT_ID" --database-name fda \
  --role-name fda -- -X -v ON_ERROR_STOP=1 -f manual_backfill.sql
```

Check the returned names, dates and count. A rollback can consume sequence numbers. Investigate skipped rows before replacing ROLLBACK with COMMIT for the approved write. Verify the saved rows and source links afterward.
