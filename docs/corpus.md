# Sample corpus

`corpus/` holds small original documents written for this repository. They describe a fictional
company and contain no real or private data; they share the repository license.

Documents can declare `acl: group1, group2` in front matter. Documents without it get the
`--acl-group` value passed to `rag-rs ingest` (default `public`). The `engineering/` documents
use `acl: engineering`, so they can be used to test permission filtering later.
