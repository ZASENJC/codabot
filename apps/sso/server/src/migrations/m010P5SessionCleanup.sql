CREATE OR REPLACE FUNCTION "markMusicPartnerSessionClosed"()
RETURNS TRIGGER AS $$
BEGIN
  IF TG_OP = 'DELETE' OR (TG_OP = 'UPDATE' AND NEW."revoked" = true) THEN
    INSERT INTO "musicPartnerClosedSessions" ("id")
    VALUES (OLD."id")
    ON CONFLICT ("id") DO NOTHING;
  END IF;
  IF TG_OP = 'DELETE' THEN RETURN OLD; END IF;
  RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER "sessionsMusicPartnerClosedTrigger"
AFTER UPDATE OF "revoked" OR DELETE ON "sessions"
FOR EACH ROW
EXECUTE FUNCTION "markMusicPartnerSessionClosed"();

INSERT INTO "musicPartnerClosedSessions" ("id")
SELECT "id" FROM "sessions" WHERE "revoked" = true
ON CONFLICT ("id") DO NOTHING;
