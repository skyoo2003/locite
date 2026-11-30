-- v6. The keyword analyzer stems Latin-script words (storage/analyzer.rs), so chunks_terms built
-- before it holds unstemmed terms. A NULL hash makes the next scan index every document again.
UPDATE documents SET sha256 = NULL;
