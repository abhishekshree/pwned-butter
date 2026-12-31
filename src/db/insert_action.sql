INSERT INTO actions (
    establishment, area, city, brand, operator, outlet_type, action_type,
    action_date, violations, compliance_score, fssai_number, details,
    platforms, source_url, source_publisher, source_headline, published_at
)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)
ON CONFLICT DO NOTHING
