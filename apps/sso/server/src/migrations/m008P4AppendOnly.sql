CREATE FUNCTION "rejectAppendOnlyMutation"()
RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
  RAISE EXCEPTION 'Table % is append-only; % is not allowed', TG_TABLE_NAME, TG_OP;
END;
$$;

CREATE TRIGGER "ledgerRejectUpdateDelete"
BEFORE UPDATE OR DELETE ON "ledger"
FOR EACH ROW EXECUTE FUNCTION "rejectAppendOnlyMutation"();

CREATE TRIGGER "ledgerRejectTruncate"
BEFORE TRUNCATE ON "ledger"
FOR EACH STATEMENT EXECUTE FUNCTION "rejectAppendOnlyMutation"();

CREATE TRIGGER "adminAuditRejectUpdateDelete"
BEFORE UPDATE OR DELETE ON "adminAudit"
FOR EACH ROW EXECUTE FUNCTION "rejectAppendOnlyMutation"();

CREATE TRIGGER "adminAuditRejectTruncate"
BEFORE TRUNCATE ON "adminAudit"
FOR EACH STATEMENT EXECUTE FUNCTION "rejectAppendOnlyMutation"();
