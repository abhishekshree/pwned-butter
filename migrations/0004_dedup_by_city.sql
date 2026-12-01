-- A chain's outlets in different cities are different events. Without city here,
-- the application-level EventKey now separates them but this constraint would
-- abort the whole insert batch on the same establishment name in two cities.

ALTER TABLE actions DROP CONSTRAINT IF EXISTS actions_no_dupe_events;

ALTER TABLE actions ADD CONSTRAINT actions_no_dupe_events
    EXCLUDE USING gist (
        (lower(establishment)) WITH =,
        action_type WITH =,
        (coalesce(lower(city), '')) WITH =,
        daterange(action_date - 5, action_date + 5, '[]') WITH &&
    );
