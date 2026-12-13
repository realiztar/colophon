# Contributing to Colophon

Thank you for wanting to help. Colophon is still in Phase 0, a technical trial, so the code changes quickly and many parts are experiments. Ideas and bug reports are worth as much as code.

## Reporting a bug or suggesting an idea

Open an [issue](https://github.com/realiztar/colophon/issues/new/choose) and pick the matching template. For a bug, say what happened, what you expected and on which device (system, Colophon version). A screenshot helps a lot.

For a security problem, do not open a public issue: use **Report a vulnerability** in the repository's **Security** tab, which reaches the maintainers privately.

## Before sending code

For larger changes, open an issue first so we can talk about the idea. That way nobody spends time on something that does not fit the project's direction.

Before sending a change, make sure these pass:

```bash
cargo fmt --all
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace
```

## How we write

- **Everything in the repository is in English**: code, comments, documentation, commits and issues.
- **No `unsafe`.** The workspace forbids it.
- **Comments explain why**, not what the code already says.
- **Interface text is translated.** Every new string ships in English and Spanish, the two languages the app supports.
- **Design:** no gradients, glows or emoji; animations respect the reduce-motion setting.

## What Colophon will not do

So nobody is surprised, these are not accepted:

- Bypassing DRM or helping to do so.
- Linking to or recommending pirate download sites. Legal sources only.
- Including copyrighted books in the repository or the app.
- Telemetry, analytics or required accounts.
- Sending data to an AI service without the person asking for it.

## License

By sending a change you agree that it is published under the project's license, [GPL-3.0-or-later](LICENSE).
