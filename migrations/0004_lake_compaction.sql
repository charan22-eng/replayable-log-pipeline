CREATE TABLE compactions (
    id text PRIMARY KEY,
    dataset text NOT NULL,
    lake_key text NOT NULL UNIQUE,
    event_count integer NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE compact_members (
    job_id bigint PRIMARY KEY REFERENCES jobs(id),
    compaction_id text NOT NULL REFERENCES compactions(id)
);
