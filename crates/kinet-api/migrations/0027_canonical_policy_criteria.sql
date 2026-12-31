-- Criteria on select fields now hold the exact option key, as the API saves them since this
-- version. Matching ignored case and surrounding spaces before, so no policy changes its meaning.
UPDATE approval_policies p
SET criteria = p.criteria || canonical.entries
FROM (
    SELECT p.id,
           jsonb_object_agg(
               f.field_key, lower(btrim(p.criteria ->> f.field_key, E' \t\r\n'))
           ) AS entries
    FROM approval_policies p
    JOIN ticket_field_definitions f
      ON f.tenant_id = p.tenant_id
     AND f.scope IN ('global', p.ticket_type)
     AND f.storage_kind = 'detail'
     AND f.field_kind IN ('select', 'multi_select')
     AND p.criteria ? f.field_key
    GROUP BY p.id
) canonical
WHERE canonical.id = p.id;
