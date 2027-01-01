# Security

Found a security problem in AnyBoard, the desktop app or AnyBoard Cloud? Write to **contato@ifsolucoes.com** with
"Security" in the subject. Please do not open a public issue for it.

Tell us what happens, the version (`devboard version`) and the steps to see it. Do not send passwords, keys or other
people's data, and test only on your own boards and account.

## What an approval protects

A column that asks for approval keeps agents from starting a card before the person says yes. The yes counts when it is given in
the window of the desktop app, connected to the Cloud from that same window, or on the page of AnyBoard Cloud; one that reaches the
Cloud any other way waits to be confirmed there. It is a gate for agents that work through AnyBoard, not a barrier against a
program that controls the computer of the person: whatever runs as them can act as them. Install only what you trust.

The connection to the Cloud follows the network settings of the computer, so it works behind a company proxy. On Linux these
include the proxy and the certificates set for the user's programs: whoever sets them is trusted with that connection.

## Other accounts of the same computer

The page, its API and `/mcp` listen on `127.0.0.1` only. On Windows and Linux the server also asks the system, once for each
connection, which account opened it, and answers 403 to a program of another account before anything else. The same person with
administrator rights (`sudo` on Linux) is served. On Windows, a program that runs as a service of the system is another account.

- When the system does not say whose connection it is, the server answers it, so that normal use does not stop. That is always
  so on a Mac: there, do not leave AnyBoard running while people you do not trust use the same computer.
- A proxy, a container or a tunnel that you run connects as you: whoever reaches it reaches your boards.
- An administrator of the computer can read your files, and a program that runs as you can do what you do.

Fixes go into the newest version. [Updating](README.md#storage-upgrades-and-going-back) keeps your boards.
