-- The same name can arrive with composed or decomposed accents ("é" as one
-- code point or "e" + U+0301). The old lower() key treated them as different
-- outlets, so every report after the first slipped past dedup.
--
-- Existing duplicates are cleaned up manually before this runs; the new
-- constraint refuses to be added while any remain.

-- Canonical Unicode in the backstop too, so a composed/decomposed pair can
-- never both land. The app-level EventKey also folds accents.
ALTER TABLE actions DROP CONSTRAINT IF EXISTS actions_no_dupe_events;

ALTER TABLE actions ADD CONSTRAINT actions_no_dupe_events
    EXCLUDE USING gist (
        (normalize(lower(establishment), NFC)) WITH =,
        action_type WITH =,
        (coalesce(lower(city), '')) WITH =,
        daterange(action_date - 5, action_date + 5, '[]') WITH &&
    );

-- Reports label the same raid as a suspension or a stop-business order. Two
-- labels on the same day are one event unless one of them is a reopening.
ALTER TABLE actions ADD CONSTRAINT actions_no_dupe_same_day
    EXCLUDE USING gist (
        (normalize(lower(establishment), NFC)) WITH =,
        (coalesce(lower(city), '')) WITH =,
        action_date WITH =
    ) WHERE (action_type <> 'reopened');
