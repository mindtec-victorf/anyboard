# Windows and WSL

On WSL the launcher runs the Windows devboard: the data is the Windows one (`%USERPROFILE%\.devboard`, the same
the desktop app and the Cloud sign-in use) and POSIX paths you pass
(`--repo .`, `attach /home/...`) are translated. To move boards kept on WSL, the person stops `devboard serve` and the
app and copies `devboard.db` and the board folders from the old data folder to `<Windows home>/.devboard`; never do it
for them. `DEVBOARD_WSL=native`, `DEVBOARD_BINARY` or a `DEVBOARD_HOME` on the Linux side keep the Linux devboard and
its data (the last one with a one-time notice that the data was not moved); a `DEVBOARD_HOME` under `/mnt/<drive>/` goes
to the Windows devboard.

When WSL fails to start the Windows program (`accept4 failed`), the launcher tries up to 3 times by itself; if it still
says so, run the command again.
