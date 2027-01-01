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

Fixes go into the newest version. [Updating](README.md#storage-upgrades-and-going-back) keeps your boards.
