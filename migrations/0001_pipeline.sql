CREATE TABLE pipeline (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    stream_id uuid NOT NULL,
    active_release text
);

CREATE TABLE sources (
    id text PRIMARY KEY,
    profile jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE releases (
    id text PRIMARY KEY,
    engine text NOT NULL,
    packs jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE checkpoints (
    partition_id integer PRIMARY KEY,
    next_offset bigint NOT NULL CHECK (next_offset >= 0)
);

CREATE TABLE segments (
    id text PRIMARY KEY,
    partition_id integer NOT NULL REFERENCES checkpoints(partition_id),
    start_offset bigint NOT NULL,
    end_offset bigint NOT NULL CHECK (end_offset > start_offset),
    blob_key text NOT NULL UNIQUE,
    sha256 text NOT NULL,
    first_received timestamptz NOT NULL,
    last_received timestamptz NOT NULL,
    record_count integer NOT NULL,
    verified boolean NOT NULL DEFAULT false,
    UNIQUE (partition_id, start_offset)
);

CREATE INDEX segments_received ON segments (first_received, last_received) WHERE verified;

CREATE TABLE imports (
    id uuid PRIMARY KEY,
    source_id text NOT NULL REFERENCES sources(id),
    sha256 text NOT NULL,
    byte_count bigint NOT NULL,
    chunks jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE replays (
    id uuid PRIMARY KEY,
    baseline_release text NOT NULL REFERENCES releases(id),
    candidate_release text NOT NULL REFERENCES releases(id),
    selection jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    published_name text UNIQUE
);

CREATE TABLE jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    segment_id text NOT NULL REFERENCES segments(id),
    dataset text NOT NULL,
    release_id text NOT NULL REFERENCES releases(id),
    replay_id uuid REFERENCES replays(id),
    lease_token uuid,
    lease_until timestamptz,
    retry_at timestamptz NOT NULL DEFAULT now(),
    attempts integer NOT NULL DEFAULT 0,
    lake_key text,
    projection_key text,
    search_done boolean NOT NULL DEFAULT false,
    event_count integer,
    last_error text,
    UNIQUE (segment_id, dataset)
);

CREATE INDEX jobs_pending ON jobs (retry_at, id) WHERE NOT search_done OR lake_key IS NULL;
CREATE INDEX jobs_replay ON jobs (replay_id, dataset) WHERE replay_id IS NOT NULL;

CREATE TABLE audit (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    occurred_at timestamptz NOT NULL DEFAULT now(),
    actor text NOT NULL,
    action text NOT NULL,
    subject text NOT NULL
);
