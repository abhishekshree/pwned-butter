# Manual backfill

## Check for gaps

```sql
SELECT id, started_at, status, articles_seen, articles_new,
       actions_upserted, llm_calls, details - 'processed_urls' AS metrics, error
FROM fetch_runs
WHERE details->>'source' IS DISTINCT FROM 'manual_backfill'
ORDER BY id DESC LIMIT 10;
```

Check failures, rejections and duplicates before filling a gap. Compare branch names, aliases and nearby dates against earlier coverage.

Confirm the action date for each outlet. Permission to reopen alone is insufficient. Keep group findings out of individual violations. Preserve the source URL and publication time. Follow the [prompt](../src/prompts/system.txt), [codes](../src/models.rs) and [validation rules](../src/validation.rs).

## Preview the transaction

Save the SQL below as `manual_backfill.sql` with reviewed rows in place of the example. Double embedded single quotes.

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
