-- Load the committed manifest's Parquet paths through scripts/lake_query.py.
SELECT
    time_bucket(INTERVAL '1 minute', to_timestamp(received_ms / 1000.0)) AS minute_utc,
    source_id,
    release_id,
    count(*) AS captures,
    count(*) FILTER (WHERE status = 'quarantined') AS quarantined,
    count(*) FILTER (WHERE status = 'partial') AS partial,
    count(*) FILTER (WHERE disposition = 'allowed') AS allowed,
    count(*) FILTER (WHERE disposition IN ('blocked', 'dropped')) AS denied,
    count(DISTINCT source_ip) AS unique_sources,
    count(DISTINCT destination_ip) AS unique_destinations,
    sum(bytes_total) AS bytes_reported,
    count(bytes_total) AS captures_with_bytes
FROM perimeter_events
GROUP BY minute_utc, source_id, release_id
ORDER BY minute_utc, source_id, release_id;
