WITH retry_urls AS (
    SELECT jsonb_array_elements_text(details->'retry_urls') AS url
    FROM fetch_runs
    WHERE started_at > $1
),
recent_actions AS (
    SELECT source_url AS url
    FROM actions
    WHERE created_at > $1
      AND NOT EXISTS (
          SELECT 1
          FROM retry_urls
          WHERE retry_urls.url = actions.source_url
      )
),
repeated_retries AS (
    SELECT url
    FROM retry_urls
    GROUP BY url
    HAVING count(*) >= 2
),
processed_urls AS (
    SELECT jsonb_array_elements_text(details->'processed_urls') AS url
    FROM fetch_runs
    WHERE started_at > $1
)
SELECT url FROM recent_actions
UNION
SELECT url FROM repeated_retries
UNION
SELECT url FROM processed_urls
