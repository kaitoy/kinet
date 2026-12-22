ALTER TABLE users
    ADD COLUMN avatar_style TEXT NOT NULL DEFAULT 'emblem'
    CHECK (avatar_style IN ('emblem', 'critter'));
