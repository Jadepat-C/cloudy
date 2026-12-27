# Webhooks

An administrator adds an address under **Account → Webhooks**. Cloudy then posts a JSON message there for every
entry in the history of any file that administrator can see (their own, and what is shared with them). Other
people's private files are never mentioned.

```json
{ "id": "…", "event": "added", "actor": "alice", "detail": "", "at": 1798000000000,
  "file": { "id": "…", "name": "report.docx", "path": "docs/report.docx", "shared_root": null, "is_dir": false, "size": 1234 } }
```

Events: `added`, `updated`, `edited`, `renamed`, `moved`, `deleted`, `restored`, `restored_version`, `shared`,
`link_created`, and `ping` (the Test button).

## Checking the signature
Each request has `X-Cloudy-Timestamp` (seconds) and `X-Cloudy-Signature: sha256=<hex>`: the HMAC-SHA256, keyed with the
secret shown when the hook was added, of `<timestamp>.<body>`. Reject old timestamps.

## Delivery
Answer with a 2xx status within 10 seconds. Redirects are not followed. A failed message is tried again after 30 s,
2 min, 10 min, 1 h and 6 h, then dropped; `id` stays the same, so repeats can be recognised.
