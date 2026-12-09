SELECT
    source_ip, destination_ip, vendor, source_id, count(*) AS denied_records,
    count(DISTINCT event_id) AS distinct_captures
FROM perimeter_events
WHERE disposition IN ('blocked', 'dropped')
  AND status IN ('normalized', 'partial')
GROUP BY source_ip, destination_ip, vendor, source_id
ORDER BY denied_records DESC, vendor;
