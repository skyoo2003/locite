-- v5. Passages now embed with the chunk title (file name and section path) before the text
-- (ingest/pipeline.rs embed). A NULL hash makes the next scan index every document again.
UPDATE documents SET sha256 = NULL;
