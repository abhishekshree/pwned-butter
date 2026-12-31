SELECT DISTINCT action.establishment, action.city, action.action_type, action.action_date
FROM unnest($1::date[]) AS candidate(action_date)
JOIN actions AS action
  ON action.action_date BETWEEN candidate.action_date - 10
                            AND candidate.action_date + 10
