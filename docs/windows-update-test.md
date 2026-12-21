# Windows update regression test

Use a disposable Windows account with a previous release installed. Save a test
playlist and enable close-to-tray. Record the installed path and version.

1. Serve a newer Setup build through the test update manifest. Start the update
   from Settings in the previous release. This exercises the legacy filename
   detection because the previous client passes no installer arguments.
2. Complete Setup. Verify the old process exits, Setup shows no running-app
   warning, and exactly one new SpottyPlaylist window opens automatically.
   Check the new version, executable path, playlist and settings.
3. Quit from the tray. Confirm no SpottyPlaylist process remains. Reopen from
   the Start menu and verify the window appears.
4. Repeat with the patched client and another newer build. Hide the app in the
   tray during download. Check the same results and inspect the latest Setup
   log in %TEMP% for the launched executable.
5. Cancel Setup before installation and verify the existing version still
   opens manually. Run the normally named standalone Setup and confirm that
   clearing the launch checkbox leaves the app closed.

Repeat for both per-user and all-users installs. Check that the relaunched
process runs as the original user after elevation.
