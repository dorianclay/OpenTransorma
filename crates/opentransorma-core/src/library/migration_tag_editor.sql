-- The tag editor (crate::tag_editor, docs/spec/tag-editing.md).
--
-- A failed tag write keeps the edit it tried, so the Housekeeping Crate's **Retry
-- write** can try it again: `edit` is a JSON object (`changes`, the field changes, and
-- `cover`: null, "replace" or "remove"), and `cover` holds the new front cover's bytes
-- when the edit replaced it. Failures recorded before this have neither, and can't be
-- retried.
ALTER TABLE write_failure ADD COLUMN edit TEXT;
ALTER TABLE write_failure ADD COLUMN cover BLOB;
