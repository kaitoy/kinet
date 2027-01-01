-- The users that are people. Service accounts of API keys are users too, so that they can be the
-- author of what a key does, but nobody can manage, count, or ask them.
-- A view keeps the columns it was created with: run CREATE OR REPLACE VIEW again after adding
-- columns to users.
CREATE VIEW people AS SELECT * FROM users WHERE role <> 'service';
