# Running Colophon Connect

The live Worker is `colophon-connect` at [its Cloudflare URL](https://colophon-connect.realiztar-colophon.workers.dev). It uses `colophon-connect-alpha` with new registration disabled. The previous `colophon-connect` database remains in Cloudflare, detached from the current version. The prior Worker version is `2823e68d-f5c6-4f2e-9bb7-cde09d2a06c0`. In the Cloudflare account that owns the deployment, check the D1 UUID and the HTTPS address under Workers & Pages. The UUID in the repository is a placeholder. Keep Cloudflare credentials out of the app and source tree.

## Portable ALPHA deployment

Many Connect features are still in development. The app shows the ALPHA notice on the sign-in form, account tabs and Connect settings in English and Spanish.

The generated Cloudflare configuration sets `COLOPHON_REGISTRATION=closed` to block new accounts. Existing accounts still use the sign-in and recovery routes. Before replacing an existing Worker, review any bindings used by its deployed code and verify that existing accounts can still sign in.

To create the portable package, install the Rust WebAssembly target and the wasm-bindgen CLI version pinned in `connect-worker/Cargo.lock`. Run `python3 connect-worker/package-alpha.py` from the repository root. Set `WASM_BINDGEN_BIN` if the binary is outside PATH. The resulting `out/Colophon-Connect-Alpha.zip` includes a precompiled Worker, migrations, corresponding source and [deployment instructions](../connect-worker/DEPLOY.txt).

Extract the ZIP into a new folder and use Node.js 24 LTS. Run `npm ci --include=dev` followed by `node publish.mjs --local-only` for a packaging check. For live deployment, run `node publish.mjs` instead, or launch `Publish.cmd` on Windows. The script asks which account to use when there are multiple accounts. Confirm ownership of both the Worker and D1 before typing `PUBLISH`. For an existing deployment, review custom routes, database compatibility and recovery options first. The script exports an existing D1 database into a private directory under your home directory before applying migrations. Verify the backup independently. For a customized installation use the manual checklist below.

Once deployed, the script checks the public URL and schema. Enter the verified base URL in Connect or set the Actions variable described below. The health check alone does not validate device sync or server capacity.

## Release checklist

1. Back up the existing database. Restore a copy in isolation before relying on a backup. Treat every backup as sensitive account data.
2. For Cloudflare, install the pinned dependencies with `npm ci` in `connect-worker`. Check the account with `npx wrangler whoami`. Run `node prepare-config.mjs` to resolve the existing database by name or provide `COLOPHON_D1_ID`. Verify the generated `wrangler.remote.toml` before using any remote administration commands. Back up the database, then run `npx wrangler d1 migrations apply colophon-connect-alpha --remote --config wrangler.remote.toml` and `npx wrangler deploy --config wrangler.remote.toml`. SQLite runs the same schema at startup. The pre-salt password schema remains unsupported.
3. From the repository root, run `python3 tools/check-connect.py "$COLOPHON_CONNECT_URL"`. The public `GET /v1/health` checks required database columns and returns a JSON string of `"ready"`. An external monitor can check this route. Track Worker errors, CPU and D1 quotas separately in Cloudflare.
4. Set the repository Actions variable `COLOPHON_CONNECT_URL` to the verified HTTPS base URL without `/v1`. Rebuild Android and desktop. The workflow defaults to the active ALPHA URL. Local builds can omit the address for manual entry.
5. Use a disposable server for the integration suite. It creates users and writes test data. The local command is `COLOPHON_CONNECT_TEST_URL=http://127.0.0.1:8787 cargo test -p colophon-connect --test connect`. Run `python3 tools/check-connect.py http://127.0.0.1:8787 --local-sample` for a small concurrency check. It measures only health requests.

## Account support

Generate a recovery code under Edit profile while signed in. Confirm the password, save the code privately and close the sheet. Generating a new code replaces the old one. Forgot your password uses the username, code and new password. The reset consumes the code and revokes existing sessions. There is no email recovery. Support cannot retrieve a lost code.

Administrators use database access directly. Run these commands from the repository root with the appropriate file or binding. For D1, replace `--sqlite connect.sqlite` with `--d1 local` or `--d1 remote`. D1 exports SQL and the SQLite tool creates a database file.

```sh
python3 tools/connect-admin.py --sqlite connect.sqlite status
python3 tools/connect-admin.py --sqlite connect.sqlite reports
python3 tools/connect-admin.py --sqlite connect.sqlite suspend USERNAME
python3 tools/connect-admin.py --sqlite connect.sqlite restore USERNAME
python3 tools/connect-admin.py --sqlite connect.sqlite backup private-backup.sqlite
```

Suspension revokes tokens and blocks sign-in. Restoration requires a fresh sign-in. A report disappears when either account is deleted. Group endpoints return 404 and existing group tables are preserved.

## Android and desktop checks

Use SDK platform 36 or later, build tools 35 or later, and NDK r28 or later. `COLOPHON_SPIKE=ui-slint COLOPHON_BUNDLE_BOOKS=0 tools/android/build-apk.sh` builds an ARM64 development APK without demo books. Set `COLOPHON_PREVIEW=1` for an independent installation with its own data under `dev.colophon.preview`. Retain the same signing key for upgrades. Uninstalling the previous app can remove its private library.

- On a phone and desktop, import the same DRM-free book. Sign into the same test account. Read, close the book and sync in each direction. Check reset, exclusions, time and progress.
- Background the phone while reading, reopen it and check that time spent away was excluded. Restart the app and check the saved session. Sign out and relaunch. Check a failed connection with airplane mode.
- Test avatar selection, cancellation, export through the system picker, the weekly widget and browser links from an OPDS catalog. Verify that previously enabled group settings stay off.
- Try recovery from the other device. Confirm that the previous token expires and that repeating the code fails.
- On desktop, set `COLOPHON_TESSERACT` to the absolute path of a trusted Tesseract executable and `COLOPHON_OCR_LANG` to an installed language such as `spa` or `spa+eng` for accented OCR. Pages are passed locally over stdin. Android uses the original ocrs models.
- Windows releases can use the Actions secrets `WINDOWS_SIGNING_PFX` (base64 PFX) and `WINDOWS_SIGNING_PASSWORD`. With no certificate the workflow warns and creates unsigned builds. Verify both application and installer on Windows before distribution.
