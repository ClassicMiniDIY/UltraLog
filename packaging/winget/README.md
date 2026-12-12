# winget

`ClassicMiniDIY.UltraLog` for the Windows Package Manager community repository
(`microsoft/winget-pkgs`). The package is the release zip as it is: `InstallerType: zip` with
`NestedInstallerType: portable`, so no installer is built and the in-app updater's asset contract
(`ultralog-windows.zip` holding `ultralog.exe`) is unchanged. winget does not require a code
signature; each submission is scanned by antivirus engines and reviewed by a moderator.

`manifests/` mirrors the winget-pkgs layout and holds the manifest for the first submission. After
that, winget-pkgs is the source of truth and this folder is not updated per release.

## First submission (by hand, once)

`wingetcreate update` and every release automation need a version already in winget-pkgs, so the
first one is a manual pull request.

1. On Windows, check the manifest and test the install in the sandbox:

   ```powershell
   winget validate --manifest packaging\winget\manifests\c\ClassicMiniDIY\UltraLog\3.5.1
   winget settings --enable LocalManifestFiles
   winget install --manifest packaging\winget\manifests\c\ClassicMiniDIY\UltraLog\3.5.1
   ultralog
   ```

   If a newer release exists by then, change `PackageVersion`, the URL, `InstallerSha256` (the
   GitHub asset digest, upper case), `ReleaseDate` and `ReleaseNotesUrl` first.
2. Submit: `wingetcreate submit packaging\winget\manifests\c\ClassicMiniDIY\UltraLog\3.5.1`
   (it forks winget-pkgs and opens the PR), or copy the folder into a winget-pkgs fork and open
   the PR by hand.
3. Answer the moderator if the antivirus scan flags the unsigned binary (label
   `Binary-Validation-Error`): submit the file to Microsoft as a false positive and ask for a re-run.

## Every release after that (automatic)

The `winget` job in `.github/workflows/release.yml` runs after each stable release and runs
`wingetcreate update ClassicMiniDIY.UltraLog --version <x.y.z> --urls <zip url> --submit`. It needs
the repository secret `WINGET_TOKEN`: a classic personal access token with the `public_repo` scope
(fine-grained tokens cannot open a PR from a fork). That scope can write to every public repo its
owner can, so issue it from a machine account that owns only the winget-pkgs fork, not from a
maintainer account. The job skips with a notice while the secret is unset, the package is not in
winget-pkgs yet (HTTP 404), or the tag is not a plain `vX.Y.Z`. Any other lookup failure (an
expired token gives 401) fails the job, which is `continue-on-error`, so the release is never
failed. wingetcreate is pinned to v1.28.1.0 and hash-checked; to upgrade it, change the URL and the
SHA-256 (the GitHub asset digest) together.

## Test before the first submission: the in-app updater

winget installs a portable package into
`%LOCALAPPDATA%\Microsoft\WinGet\Packages\ClassicMiniDIY.UltraLog_*\` and links `ultralog` from
`%LOCALAPPDATA%\Microsoft\WinGet\Links`. The in-app updater replaces the running exe in place.
Untested; check these in Windows Sandbox with an older version installed through winget:

1. Started from the Start menu or the package folder, the in-app update replaces the package file.
   Expected side effect: `winget list` shows the old version until `winget upgrade` runs.
2. Started as `ultralog` from a terminal (through the link), `current_exe()` may return the link,
   and the update may write onto the link instead of the package file.
3. After an in-app update, `winget upgrade` and `winget uninstall` may refuse the changed file as
   modified (needing `--force`).

If 2 or 3 is real, the updater should detect a path under `\Microsoft\WinGet\` and tell the user
to run `winget upgrade` instead of swapping the file. That is an app change in `src/updater.rs`.
