-- Migration 0002: Twitch submissions, local submitter/approver display names, and updater metadata.
-- Strictly additive ALTER TABLE statements so existing history, rules, and DPAPI tokens are preserved.

ALTER TABLE track_history ADD COLUMN submitter_platform TEXT NOT NULL DEFAULT 'DISCORD';
ALTER TABLE track_history ADD COLUMN submitter_name TEXT NOT NULL DEFAULT '';
ALTER TABLE track_history ADD COLUMN approved_by_name TEXT;

ALTER TABLE approval_queue ADD COLUMN resolved_by_name TEXT;
