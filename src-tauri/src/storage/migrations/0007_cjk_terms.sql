-- v7. The keyword analyzer segments Japanese (IPADIC) and Chinese (Jieba) text
-- (storage/analyzer.rs); before, a CJK sentence indexed as one term. A NULL hash makes the next
-- scan index every document again.
UPDATE documents SET sha256 = NULL;
