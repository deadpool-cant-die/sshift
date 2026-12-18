# Input preview settings

- `mod.json` declares the palette entry and overlay. Keep visible labels in Korean and use the Herdr theme.
- Validate host aliases, terminal IDs and creation times before building paths. Pass arguments as separate values to the process APIs.
- Keep grants scoped to one host, ID and creation time. Match `../../src/security.rs` for expiry and rejection rules. Never store typed input.
- Verify that two terminals remain independent and that revoking one takes effect before its next key. Exclude generated SDK and editor files.
