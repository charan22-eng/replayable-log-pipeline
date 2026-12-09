ALTER TABLE checkpoints ADD COLUMN broker_high bigint NOT NULL DEFAULT 0;
ALTER TABLE checkpoints ADD COLUMN checked_at timestamptz NOT NULL DEFAULT '-infinity';
