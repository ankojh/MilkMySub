-- Old samples have no evidence of the plan or pool identity at the time.
-- Do not fill these from the current account.
ALTER TABLE observations ADD COLUMN context TEXT;
