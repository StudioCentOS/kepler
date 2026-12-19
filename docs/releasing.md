# Releasing Kepler

One repository, one number, one Linux build on the self-hosted runner. Mac and Windows are built by hand on the maintainer's machine.

## One pipeline

`.github/workflows/release.yml` at the root is Kepler's release pipeline. There is no separate desktop export pipeline.

## One version, in one file

`package.json` at the root owns the number. Two files follow it: `desktop/package.json` and `Cargo.toml` (`[workspace.package]`).

```
node scripts/version.mjs            # print the four numbers, exit 1 when they disagree
node scripts/version.mjs --set 0.2.0
```

CI runs the check in the Web job, so a pull request that changes one manifest and not the others stops there. The release workflow runs it again on the tag: the tag has to equal `v` plus the root version, or nothing is built.

## Cutting a release

1. Merge everything on `main` and wait for CI to be green on that commit. CI includes the dependency vulnerability gate (`scripts/osv-scan.mjs`); a risk accepted on purpose is listed with its reason in `.osv-accepted.json`.
2. Raise the number in one pull request, `node scripts/version.mjs --set 0.2.0` followed by `cargo update -w --offline` (so `Cargo.lock` carries the number too), and merge it. The number lives in three files: the root `package.json` owns it, `desktop/package.json` and the workspace `Cargo.toml` follow, and `node scripts/version.mjs` fails when they disagree.
3. Move the `Unreleased` entries of `CHANGELOG.md` under the new version and date.
4. Tag the merge commit and push the tag. `git tag v0.2.0 <sha> && git push origin v0.2.0`. Only the maintainer tags.
5. `.github/workflows/release.yml` builds the Linux packages on a GitHub-hosted runner, checks them, writes `SHA256SUMS` and an SPDX software bill of materials (`kepler-sbom.spdx.json`), attests the build provenance of the packages, the checksums and the SBOM, and puts them all in a draft release named after the tag.
6. Build Mac and Windows by hand on the maintainer's machines and attach them to that draft. The commands are the ones in the workflow, with the same verify steps, from a checkout of the tag.
7. Download the AppImage from the draft and prove it answers on a machine with a display before publishing:

   ```bash
   GEMINI_API_KEY=... ./scripts/prove-appimage.mjs ~/Downloads/Kepler-0.2.0-linux-x86_64.AppImage
   ```

   The script starts a virtual display, runs the downloaded AppImage on it, clicks the composer, types a turn and presses Ctrl+Enter, then reads the answer the app stored in its own SQLite file. It exits 0 only when an `assistant` turn with text follows our `user` turn; `Not Found`, a missing provider, a blank window or a timeout are failures. It writes three screenshots to the profile directory (or to `KEPLER_PROOF_SHOTS`). The debugger is not used: a packaged build refuses `--remote-debugging-port` on purpose (`guard.ts`), because the console would reach the bridge as a signed-in user.

8. Check the attestation of what you downloaded: `gh attestation verify <file> --repo StudioCentOS/kepler`.
9. Read the draft, publish it. Publishing is the maintainer's decision, not the workflow's.

The Linux job refuses to build when the tag does not match the version, when the manifests disagree, or when an unsigned package carries `app-update.yml`. An unsigned build must not install its own updates, and the in-app updater accepts only an AppImage whose build attestation verifies.

## Upgrading a running server

1. Back up first: `scripts/backup-db.sh` (see [backup.md](backup.md)). Migrations only move forward and run when the server starts.
2. Read the migrations in the release. Additive ones need no more; a destructive one needs the decision in [0019](decisions/0019-migrations-gate.md).
3. Replace the binary and restart the service. Check `/ready`, then compare the checksum of the running executable with the published `SHA256SUMS`.
4. To go back, restore the dump into an empty database with `scripts/restore-db.sh` and start the previous binary against it.

## What is automatic and what is not

| Step | Where | Automatic |
| --- | --- | --- |
| Linux AppImage and deb | GitHub-hosted runner | yes, on the tag |
| Checksums, SBOM, build provenance | same job | yes, on the tag |
| Draft release | same job, after the build | yes, empty until the maintainer publishes |
| Mac zip and dmg | maintainer's Mac | no |
| Windows installer | maintainer's machine | no |
| Signing and notarisation | certificates held by the maintainer | no, and never in a repository secret |
| Publishing | maintainer | no |
