# 0004 · One guide set and a gated release

**Accepted for this integration.** Hand-maintained copies of setup pages diverged across desktop archives. A hosted-only guide would leave offline and private installations without instructions.

Render the portable Markdown and the optional HTML preview from one allowlist. Adapt repository-only links in one place. Verify every extracted desktop guide and compare firmware ZIP members. Keep developer evidence outside the public guide set.

Download release artifacts into separate directories. Reject missing, empty, extra or misplaced files before flattening. Only a manual publish dispatch on main in the canonical repository receives release write permissions in the publishing job. A tag must agree with the version, changelog and source commit. Existing uploaded bytes must match.

The cost is stricter retries. A new run can change build metadata or binary bytes. A failed comparison requires review and possibly a new prerelease version. No automated deletion or replacement of mismatched assets.
