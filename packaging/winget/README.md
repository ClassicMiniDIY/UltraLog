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
(fine-grained tokens cannot open a PR from a fork). The job skips with a notice while the secret is
unset or the package is not in winget-pkgs yet, and it never fails the release.

## Known gap: the in-app updater

winget installs a portable package into
`%LOCALAPPDATA%\Microsoft\WinGet\Packages\ClassicMiniDIY.UltraLog_*\` and links `ultralog` from
`%LOCALAPPDATA%\Microsoft\WinGet\Links`. The in-app updater replaces the running exe in place, so an
in-app update works but `winget list` keeps showing the old version until `winget upgrade` runs. Not
tested on a machine yet.
