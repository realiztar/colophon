CREATE TABLE IF NOT EXISTS recovery_codes (
    user INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    hash TEXT NOT NULL
);
-- Consume the code and revoke every session in the same write as the reset.
CREATE TRIGGER IF NOT EXISTS password_changed AFTER UPDATE OF secret ON users
BEGIN
    DELETE FROM recovery_codes WHERE user = NEW.id;
    DELETE FROM tokens WHERE user = NEW.id;
    DELETE FROM failures WHERE username = NEW.username;
END;
CREATE TABLE IF NOT EXISTS suspensions (
    user INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    created INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS account_suspended AFTER INSERT ON suspensions
BEGIN
    DELETE FROM tokens WHERE user = NEW.user;
END;
-- Reports in the original schema contain integer IDs without foreign keys.
-- Never attribute a deleted reader's report to a later account with a reused ID.
CREATE TRIGGER IF NOT EXISTS remove_report_refs BEFORE DELETE ON users
BEGIN
    DELETE FROM reports WHERE reporter = OLD.id OR reported = OLD.id;
END;
