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

1. **Submit 3.5.2 or later, not 3.5.1:** only builds from 3.5.2 send a winget copy to
   `winget upgrade` (see "The in-app updater under winget" below). Submitted as
   [microsoft/winget-pkgs#504774](https://github.com/microsoft/winget-pkgs/pull/504774) on
   2026-12-12. For another manual submission, rename the folder to the new version and update
   `PackageVersion` (all three files), the `InstallerUrl` tag, `InstallerSha256` (the GitHub asset
   digest, upper case), `ReleaseDate` and `ReleaseNotesUrl`. winget-pkgs rejects a folder name
   that differs from `PackageVersion`.
2. Validate it (on Windows, or on a `windows-latest` runner as `ci/winget-updater-test` does):

   ```powershell
   winget validate --manifest packaging\winget\manifests\c\ClassicMiniDIY\UltraLog\<version>
   ```
3. Submit: `wingetcreate submit packaging\winget\manifests\c\ClassicMiniDIY\UltraLog\<version>`
   (it forks winget-pkgs and opens the PR), or copy the folder into a winget-pkgs fork and open
   the PR by hand.
4. Answer the moderator if the antivirus scan flags the unsigned binary (label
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

## The in-app updater under winget

Tested on a GitHub `windows-latest` runner (winget 1.11) on 2026-12-12, branch
`ci/winget-updater-test`, by installing 3.5.0 from a local manifest and swapping in 3.5.1 the way
the updater's batch script does:

- winget puts the exe in
  `%LOCALAPPDATA%\Microsoft\WinGet\Packages\ClassicMiniDIY.UltraLog_<source>\ultralog.exe`
  (`__DefaultSource` for the local-manifest test; `_Microsoft.Winget.Source_8wekyb3d8bbwe` from
  the community repo; `C:\Program Files\WinGet\...` with `--scope machine`)
  and adds `%LOCALAPPDATA%\Microsoft\WinGet\Links\ultralog.exe`, a real symbolic link to it.
- Started as `ultralog` from a terminal, `std::env::current_exe()` returns the **link** path.
- `copy /Y` onto the link follows it: the link stays, the package file is replaced. So the swap
  itself works from either path.
- After that, `winget list` still shows the old version, and `winget upgrade` fails with
  "Unable to remove Portable package as it has been modified; to override this check use --force".

So a winget copy must be updated through winget. `src/updater.rs` (`installed_by_winget`) detects
the package folder or the link, user or machine scope or a custom root, and the update dialog shows `winget upgrade ClassicMiniDIY.UltraLog` with a Copy
button instead of Download & Install. Apps from 3.5.1 and older do not have this check: a user
who installs one of them through winget and updates in-app needs `winget upgrade --force` once.
